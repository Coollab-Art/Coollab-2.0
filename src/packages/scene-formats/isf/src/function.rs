//! An ISF whose every pass is a function of a position (`ParsedStages::is_a_function`), reading
//! each of its images through its read functions, composed by whatever reads it. See
//! `331-Foreign Code Composed as Functions.md`.

use super::buffer_reads::functions_reached;
use super::compile::{
    IsfParameters, ParsedStages, WiredRead, buffer_format, collect_named_buffers, determine_passes,
    isf_texture_read,
};
use super::inputs::{
    ISF_BUILTINS, add_audio_images_read_as_colors, add_isf_variable_inputs, load_imported_images,
    value_field_name,
};
use super::parse as isf;
use super::pass_nodes::{
    IfUnwritten, NamedBufferReads, create_render_size_expressions, render_size_key,
};
use super::pass_shaders::isf_defines;
use super::shader_code::ShaderCodeBuilder;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirStored, HirValueFunction, ValueFunctionType};
use compiler::pin::{InputPinGroup, IntoOutputPin, OutputPin, TypedAtConstruction};
use compiler::{CodeEnvironment, GlslUniformBlock, convert_implicitly, glsl_type_of_encoding};
use runtime::operations::prelude::{DataType, DtyColorImage, DtyImageSize, SamplerFilter};
use scene_format::FileOnDisk;
use shader_utils::{
    GL_SHADER_COLOR, ImageReadFunction, InitializerScope, alias_images_as_samplers, ast,
    gl_target_color, glsl_to_naga_module, texture_2d_declarations,
};
use slots::{
    AppliedInput, Encoding, Form, InheritedRole, InputKind, LeafType, SlotId, SlotType, Stored,
};
use std::collections::{BTreeMap, HashMap};
use tasks::TaskContext;
use utils::{Error, OptionExt, Result};

/// The uniform field `RENDERSIZE` reads: the size its pass renders at, a capture of the function.
const RENDER_SIZE_FIELD: &str = "_coollab_RenderSize";
/// The GLSL function running the ISF's `main` at a GL normalized coordinate and its pixel, its
/// uniform fields passed as its arguments.
const SHADE_FUNCTION: &str = "coollab_isf_shade";
/// The WGSL function of a position its ValueFunction is.
const FUNCTION: &str = "coollab_isf";
const USER_MAIN: &str = "_isf_user_main";

/// Appends into `graph` the functions of a position `isf`'s passes are, of `stages`: each reading
/// `gl_FragCoord` and `isf_FragNormCoord` at the position over `RENDERSIZE`, the size its pass
/// renders at, and each of its uniforms, which `parameters` feed, a capture; its images through
/// their read functions, the IMPORTED ones loaded from `files`. A pass into a TARGET is baked into
/// its buffer, as its host stores one ([`buffer_format`]); a PERSISTENT buffer keeps its last
/// frame in a state. Returns what it outputs - its last pass's function, or the buffer it renders
/// into - and a warning for each pass reading a buffer no pass wrote yet this frame.
/// `scene_name` labels its buffers. Its passes' shaders compile on slices of `task`.
pub(crate) async fn add_isf_functions(
    task: &TaskContext,
    graph: &mut HirGraph,
    stages: ParsedStages,
    isf: &isf::ParsedIsf<'_>,
    files: &BTreeMap<String, FileOnDisk>,
    scene_name: &str,
    parameters: &IsfParameters,
) -> Result<(OutputPin<TypedAtConstruction>, Vec<Error>)> {
    let passes = determine_passes(isf);
    let named_buffers = collect_named_buffers(&passes);
    let render_size = (parameters.roles).required::<DtyImageSize>(&InheritedRole::render_size())?;
    let sizes = create_render_size_expressions(
        scene_name,
        &passes,
        &parameters.inputs,
        render_size,
        graph,
    )?;

    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniforms = GlslUniformBlock::new();
    uniforms.add_builtins(&stages.variables_read, ISF_BUILTINS, &parameters.roles)?;
    add_isf_variable_inputs(isf, &parameters.inputs, &mut code_builder, &mut uniforms)?;
    // Each pass's own render size feeds it.
    uniforms.add_field(Encoding::Vector2, RENDER_SIZE_FIELD, render_size, None)?;
    for image in &stages.images_read_as_functions {
        code_builder.add_function_read(image);
    }
    // How the code reads what is wired into each value INPUT, by its uniform field.
    let applications: HashMap<String, (InputKind, Option<AppliedInput>)> =
        (isf.header.INPUTS.iter().enumerate())
            .filter_map(|(index, input)| {
                let application = parameters.applications.get(&input.NAME)?;
                Some((value_field_name(index), application.clone()))
            })
            .collect();

    let mut fragment = stages.fragment;
    // The reads no read function expresses sample the image's own texture, which the function
    // binds to what is wired in.
    let texture_declarations: String = ((0..).zip(&stages.images_reading_their_texture))
        .map(|(index, image)| texture_2d_declarations(image, 0, 2 * index, 2 * index + 1))
        .collect();
    alias_images_as_samplers(
        &mut fragment,
        &stages.images_reading_their_texture,
        InitializerScope::ExcludesDeclaredNames,
    );
    ast::rename_identifiers(&mut fragment, &[("main", USER_MAIN)]);
    let global_initializations = take_global_initializers(&mut fragment)?;
    let glsl = shade_glsl(
        &ast::emit(&fragment),
        &global_initializations,
        &texture_declarations,
        &code_builder,
        &uniforms,
    )?;
    // A pass into no buffer before the last renders what nothing reads.
    let last = passes.len().saturating_sub(1);
    let rendered: Vec<(usize, &isf::Pass)> = (passes.iter().enumerate())
        .filter(|(pass_index, pass)| pass.TARGET.is_some() || *pass_index == last)
        .collect();
    let modules =
        compile_pass_modules(task, &glsl, rendered.iter().map(|(index, _)| *index)).await?;

    let mut sources = ImageSources {
        inputs: &parameters.inputs,
        imported: load_imported_images(isf, files, graph)?
            .into_iter()
            .collect(),
        audio: add_audio_images_read_as_colors(isf, graph)?
            .into_iter()
            .collect(),
        buffers: NamedBufferReads::new(graph, &named_buffers, &sizes)?,
        reading_their_texture: &stages.images_reading_their_texture,
    };
    let mut warnings = Vec::new();
    let mut output = None;
    for ((pass_index, pass), module) in rendered.into_iter().zip(modules) {
        let size = *(sizes.get(&render_size_key(pass)))
            .internal_context("each pass has the expression of its render size")?;
        let reads = sources.pass_reads(
            graph,
            &module,
            &stages.images_read_as_functions,
            IfUnwritten::Warn {
                passes: &passes,
                pass_index,
            },
            &mut warnings,
        )?;
        let buffer = match &pass.TARGET {
            Some(target) => {
                let format = buffer_format(&passes, target)
                    .internal_context("a pass renders into its TARGET")?;
                Some((target, gl_target_color(format)?))
            }
            None => None,
        };
        let function = PassFunction {
            module,
            uniforms: uniforms.clone(),
            render_size: size,
            reads,
            stored: buffer.map(|(_, stored)| stored),
            applications: &applications,
        }
        .add_to(graph)?;
        output = Some(match buffer {
            None => function,
            Some((target, stored)) => {
                // Baked over a frame of the buffer's size, which it renders at.
                let label = format!("'{scene_name}' buffer '{target}'");
                let buffer = bake_into_buffer(graph, function, stored, size, label)?;
                sources
                    .buffers
                    .written(graph, &passes, pass_index, buffer)?;
                buffer.into_output_pin()
            }
        });
    }
    let output = output.internal_context("an ISF always has at least one pass")?;
    Ok((output, warnings))
}

/// The shader each pass of `pass_indices` compiles `glsl` into, with its `PASSINDEX`, each on a
/// slice of `task` of its own, all started at once.
async fn compile_pass_modules(
    task: &TaskContext,
    glsl: &str,
    pass_indices: impl Iterator<Item = usize>,
) -> Result<Vec<naga::Module>> {
    let compiles: Vec<_> = pass_indices
        .map(|pass_index| {
            let glsl = glsl.to_owned();
            task.cpu(move || {
                let defines = isf_defines(pass_index, RENDER_SIZE_FIELD);
                let mut module = glsl_to_naga_module(&glsl, naga::ShaderStage::Fragment, defines)?;
                // A function declares no entry point: the shader composing it does.
                module.entry_points.clear();
                Ok::<_, Error>(module)
            })
        })
        .collect();
    let mut modules = Vec::with_capacity(compiles.len());
    for compile in compiles {
        modules.push(compile.await??);
    }
    Ok(modules)
}

/// What the images an ISF reads are, by ISF name: its INPUTS, its IMPORTED images, its audio
/// INPUTS, its buffers; and those of them some read of which reads their own texture.
struct ImageSources<'i, 'b> {
    inputs: &'i HashMap<String, OutputPin<TypedAtConstruction>>,
    imported: HashMap<String, OutputPin<TypedAtConstruction>>,
    audio: HashMap<String, OutputPin<TypedAtConstruction>>,
    buffers: NamedBufferReads<'b>,
    reading_their_texture: &'i [String],
}

impl ImageSources<'_, '_> {
    /// What the pass compiled into `module` reads through its read functions: each of `images`,
    /// from what it is; a buffer no pass wrote yet this frame warned about in `warnings` as
    /// `if_unwritten` says, where the pass reads it.
    fn pass_reads(
        &mut self,
        graph: &mut HirGraph,
        module: &naga::Module,
        images: &[String],
        if_unwritten: IfUnwritten,
        warnings: &mut Vec<Error>,
    ) -> Result<Vec<WiredRead>> {
        let (shade, _) = (module.functions.iter())
            .find(|(_, function)| function.name.as_deref() == Some(SHADE_FUNCTION))
            .with_internal_context(|| format!("an ISF's function has no `{SHADE_FUNCTION}`"))?;
        let reached = functions_reached(module, shade);
        let mut reads = Vec::with_capacity(images.len());
        for image in images {
            let reads_its_texture = self.reading_their_texture.contains(image);
            let input = (self.inputs.get(image))
                .or_else(|| self.imported.get(image))
                .or_else(|| self.audio.get(image));
            let (producer, filter) = match input {
                Some(producer) => (producer.clone(), SamplerFilter::Linear),
                None => {
                    // A read of its texture counted whether or not this pass makes it.
                    // TODO(ISF) count it only where `shade` reaches the texture: an image op on
                    // its global, or a call it is passed to (an untraceable sampler, whose texture
                    // naga passes as an argument), so a pass not reading it warns of no unwritten
                    // buffer.
                    let is_read = reads_its_texture
                        || (ImageReadFunction::ALL.iter())
                            .any(|function| reached.contains(&function.name(image)));
                    let if_unwritten = if is_read {
                        if_unwritten
                    } else {
                        IfUnwritten::Nothing
                    };
                    let source = self
                        .buffers
                        .source_of(graph, image, if_unwritten, warnings)?;
                    (source.into_output_pin(), self.buffers.filter_of(image)?)
                }
            };
            reads.push((isf_texture_read(image, filter, reads_its_texture), producer));
        }
        Ok(reads)
    }
}

/// The function of a position of one pass: `module`, its shader, reading `uniforms`' fields as
/// its captures, `RENDERSIZE`'s fed by `render_size`, and each of `reads` through its read
/// functions; what it computes stored as `stored` says, where it renders into a buffer. A field
/// of a value INPUT reads what is wired into it as a Brick's input does, as its `applications`
/// say: data as its uniform, code called where the function runs, a function of its point lifted.
struct PassFunction<'a> {
    module: naga::Module,
    uniforms: GlslUniformBlock,
    render_size: OutputPin<DtyImageSize>,
    reads: Vec<WiredRead>,
    stored: Option<Stored>,
    applications: &'a HashMap<String, (InputKind, Option<AppliedInput>)>,
}

impl PassFunction<'_> {
    /// Adds it to `graph`. Rendering into a buffer that holds no overshoot, it clamps what it
    /// computes, as its host's attachment does.
    fn add_to(self, graph: &mut HirGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let Self {
            module,
            mut uniforms,
            render_size,
            reads,
            stored,
            applications,
        } = self;
        // Each uniform field a capture, read as a single value of what it stores.
        let captures: Vec<(SlotId, Encoding)> = (uniforms.fields.iter().enumerate())
            .map(|(index, field)| {
                Ok((SlotId::new(format!("isf_capture_{index}"))?, field.encoding))
            })
            .collect::<Result<_>>()?;
        let render_size_capture = {
            let (field, (id, _)) = (uniforms.fields.iter_mut().zip(&captures))
                .find(|(field, _)| field.name == RENDER_SIZE_FIELD)
                .internal_context("the render size is a capture of an ISF's function")?;
            field.producer = render_size.into_output_pin();
            id
        };
        let arguments: String = (captures.iter())
            .map(|(id, _)| format!(", {id}()"))
            .collect();
        // `gl_FragCoord` is the pixel at the position, its `y` up.
        let shaded = format!(
            "{SHADE_FUNCTION}(gl_uv_from_scene(position, size), vec2f(pixel.x, size.y - pixel.y){arguments})"
        );
        // A colour as it writes `gl_FragColor`.
        let mut computed = ValueFunctionType {
            encoding: GL_SHADER_COLOR.into(),
            form: Form::FUNCTION_OF_A_POSITION_2D,
        };
        let returned = match stored {
            Some(stored) if !stored.format().is_float() => {
                computed.encoding = stored.encoding().into();
                format!("clamp({shaded}, vec4f(0.0), vec4f(1.0))")
            }
            Some(_) | None => shaded,
        };
        let wgsl = format!(
            "fn {FUNCTION}(position: vec2f) -> vec4f {{
    let size = {render_size_capture}();
    let pixel = pixel_from_scene(position, size);
    return {returned};
}}"
        );
        let application_of = |field: &str| applications.get(field);
        let inputs = (captures.iter().zip(&uniforms.fields))
            .map(|((id, encoding), field)| {
                let read = ValueFunctionType {
                    encoding: (*encoding).into(),
                    form: Form::Value,
                };
                let kind =
                    application_of(&field.name).map_or(InputKind::Ordinary, |(kind, _)| *kind);
                (id.clone(), read, kind)
            })
            .collect();
        let mut function =
            HirValueFunction::new(wgsl, FUNCTION, computed, inputs, CodeEnvironment::none())?;
        function.set_texture_reading_code(module, SHADE_FUNCTION, reads)?;
        for (field, (id, _)) in uniforms.fields.iter().zip(&captures) {
            if let Some((_, Some(applied))) = application_of(&field.name) {
                function.apply_wired(id.as_str(), &applied.wired, applied.wired_encoding)?;
            }
        }
        for (field, (id, encoding)) in uniforms.fields.into_iter().zip(&captures) {
            // What a uniform would convert (a date into a `vec4`, an enum into an `int`) is
            // converted before the function reads it.
            let producer = if field.taken_value_type == encoding.value_type() {
                field.producer
            } else {
                let stored =
                    DataType::Slot(SlotType::Leaf(LeafType::holding(encoding, Form::Value)));
                convert_implicitly(graph, field.producer, stored)?
            };
            function.input_pin(id.as_str())?.connect(producer)?;
        }
        Ok(graph.add_node(function).into_output_pin())
    }
}

/// `function`, a pass, baked into its buffer, of `size`, stored as `stored` says, labelled `label`.
fn bake_into_buffer(
    graph: &mut HirGraph,
    function: OutputPin<TypedAtConstruction>,
    stored: Stored,
    size: OutputPin<DtyImageSize>,
    label: String,
) -> Result<OutputPin<DtyColorImage>> {
    let mut bake = HirStored::stored_as(stored, size)?;
    bake.label = Some(label);
    bake.image.connect(function)?;
    graph.add_node(bake).try_typed::<DtyColorImage>()
}

/// Removes the initializer of each global variable `fragment` declares but its constants, and
/// returns the GLSL assigning them, in order. A global initialized from a uniform (`float time =
/// TIME;`) is initialized when its shader starts; in a function, whose uniforms are its arguments,
/// it is once they are set.
fn take_global_initializers(fragment: &mut ast::TranslationUnit) -> Result<String> {
    use ast::ast::{
        DeclarationData, ExternalDeclarationData, InitializerData, StorageQualifierData,
        TypeQualifierSpecData,
    };
    let mut assignments = String::new();
    let mut assign = |name: &str, initializer: &mut Option<ast::ast::Initializer>| {
        // A list initializer (`{1., 2.}`) is no expression to assign; it is a constant anyway.
        if let Some(initializer_node) = initializer
            && let InitializerData::Simple(expression) = &initializer_node.content
        {
            assignments += &format!("{name} = {};\n", ast::emit_expression(expression)?);
            *initializer = None;
        }
        Ok::<(), utils::Error>(())
    };
    for external in &mut fragment.0 {
        let ExternalDeclarationData::Declaration(declaration) = &mut external.content else {
            continue;
        };
        let DeclarationData::InitDeclaratorList(list) = &mut declaration.content else {
            continue;
        };
        let head = &mut list.content.head.content;
        let is_const = (head.ty.content.qualifier.as_ref()).is_some_and(|qualifier| {
            (qualifier.content.qualifiers.iter()).any(|spec| {
                matches!(&spec.content, TypeQualifierSpecData::Storage(storage)
                    if matches!(storage.content, StorageQualifierData::Const))
            })
        });
        if is_const {
            continue;
        }
        if let Some(name) = &head.name {
            assign(name.content.0.as_str(), &mut head.initializer)?;
        }
        for declarator in &mut list.content.tail {
            let declarator = &mut declarator.content;
            assign(
                declarator.ident.content.ident.content.0.as_str(),
                &mut declarator.initializer,
            )?;
        }
    }
    Ok(assignments)
}

/// The GLSL of the ISF `fragment_code` as a function of a GL normalized coordinate and its pixel,
/// [`SHADE_FUNCTION`], taking each of `uniforms`' fields as an argument, in order: each a global
/// it sets, as are the globals `code_builder` reads the value INPUTS through, then
/// `isf_FragNormCoord` and `gl_FragCoord`, then the globals `global_initializations` assigns,
/// before running its `main`. It declares the stubs of the read functions `code_builder` lists,
/// and the textures `texture_declarations` declares.
fn shade_glsl(
    fragment_code: &str,
    global_initializations: &str,
    texture_declarations: &str,
    code_builder: &ShaderCodeBuilder,
    uniforms: &GlslUniformBlock,
) -> Result<String> {
    let value_declarations: String = (code_builder.value_globals.iter())
        .map(|global| global.declaration())
        .collect();
    let value_assignments: String = (code_builder.value_globals.iter())
        .map(|global| global.assignment())
        .collect();
    let mut parameters = String::new();
    let mut field_assignments = String::new();
    for (index, field) in uniforms.fields.iter().enumerate() {
        let glsl_type = glsl_type_of_encoding(field.encoding)?;
        parameters += &format!(", {glsl_type} _coollab_argument{index}");
        field_assignments += &format!("{} = _coollab_argument{index};\n", field.name);
    }
    let uniform_declarations = &uniforms.declarations;
    let read_function_stubs = code_builder.read_function_stubs();
    Ok(format!(
        "\
#define gl_FragColor isf_frag_color
#define gl_FragCoord _coollab_frag_coord
vec2 isf_FragNormCoord;
vec4 _coollab_frag_coord;
vec4 isf_frag_color;
{uniform_declarations}
{value_declarations}
{texture_declarations}
{read_function_stubs}
{fragment_code}
vec4 {SHADE_FUNCTION}(vec2 uv, vec2 pixel{parameters}) {{
{field_assignments}
{value_assignments}
    isf_FragNormCoord = uv;
    _coollab_frag_coord = vec4(pixel, 0.0, 1.0);
    isf_frag_color = vec4(0.0);
{global_initializations}
    {USER_MAIN}();
    return isf_frag_color;
}}
void main() {{}}
"
    ))
}
