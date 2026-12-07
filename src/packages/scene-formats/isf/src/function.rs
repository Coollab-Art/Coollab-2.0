//! An ISF whose every pass is a function of a position (`ParsedStages::is_a_function`): each
//! pass's `main` wrapped in a function of the point it shades, reading each image - an INPUT, an
//! IMPORTED one, a TARGET buffer - as a function of a position, through its read functions,
//! implemented where its reader composes it (`compiler::ir::ForeignCode`). A pass into a TARGET
//! is baked into its buffer at its WIDTH and HEIGHT, as its host stores it; a PERSISTENT buffer
//! keeps its last frame in a state. What the ISF outputs is its last pass: its function, which its
//! reader composes into its own shader, procedural unless the reader requires a bake, or the
//! buffer it renders into.

use super::buffer_reads::functions_reached;
use super::compile::{IsfParameters, ParsedStages, collect_named_buffers, determine_passes};
use super::inputs::{ISF_BUILTINS, add_isf_variable_inputs, load_imported_images};
use super::parse as isf;
use super::pass_nodes::{NamedBufferReads, create_render_size_expressions, render_size_key};
use super::pass_shaders::isf_defines;
use super::shader_code::ShaderCodeBuilder;
use compiler::gpu_helpers::{HirFilteredAtLevels, HirForeignReadSize, foreign_read_type};
use compiler::hir_graph::HirGraph;
use compiler::ir::{
    ForeignCode, ForeignImageRead, HirAsImage, HirValueFunction, ValueFunctionType,
};
use compiler::pin::{InputPinGroup, IntoOutputPin, OutputPin, TypedAtConstruction};
use compiler::{CodeEnvironment, GlslUniformBlock, convert_implicitly, glsl_type_of_encoding};
use runtime::operations::prelude::{DataType, DtyColorImage, DtyImageSize, SamplerFilter};
use scene_format::FileOnDisk;
use shader_utils::{
    ImageReadFunction, ReadLevels, ast, foreign_color_convention, glsl_to_naga_module,
};
use slots::{
    AcceptedEncodings, Encoding, Form, Format, InheritedRole, InputKind, LeafType,
    ResolutionSource, SlotId, SlotType, StorageFormats, StorageRequirement, Stored,
};
use std::collections::{BTreeMap, HashMap};
use tasks::TaskContext;
use utils::{Error, OptionExt, Result, stable_hash_two_strings};

/// The uniform field `RENDERSIZE` reads: the size its pass renders at, a capture of the function.
const RENDER_SIZE_FIELD: &str = "_coollab_RenderSize";
/// The GLSL function running the ISF's `main` at a GL normalized coordinate, its uniform fields
/// passed as its arguments.
const SHADE_FUNCTION: &str = "coollab_isf_shade";
/// The WGSL function of a position its ValueFunction is.
const FUNCTION: &str = "coollab_isf";
const USER_MAIN: &str = "_isf_user_main";
/// The name `HirAsImage` takes the resolution of a bake from.
const RESOLUTION: &str = "resolution";

/// How the TARGET buffer `name` of `isf`, of `passes`, is stored: in 32-bit floats where the first
/// pass into it is FLOAT, else in 8 bits, as its host stores one - but in 16-bit floats where it is
/// PERSISTENT, so what accumulates over frames does not round off (trails that never fully fade).
/// `None` when no pass renders into it.
fn buffer_format(passes: &[isf::Pass], name: &str) -> Option<Format> {
    let first = (passes.iter()).find(|pass| pass.TARGET.as_deref() == Some(name))?;
    Some(match (first.FLOAT, first.PERSISTENT) {
        (Some(true), _) => Format::F32,
        (Some(false) | None, Some(true)) => Format::F16,
        (Some(false) | None, Some(false) | None) => Format::UNORM8,
    })
}

/// How the image an ISF that is a function outputs is stored, when its last pass renders into a
/// TARGET buffer: its buffer's ([`buffer_format`]); `None` when it outputs its function.
pub(crate) fn output_buffer_format(isf: &isf::ParsedIsf) -> Option<Format> {
    let passes = determine_passes(isf);
    let target = passes.last()?.TARGET.as_deref()?;
    buffer_format(&passes, target)
}

/// Appends into `graph` the functions of a position `isf`'s passes are, of `stages`: each reading
/// `gl_FragCoord` and `isf_FragNormCoord` from the position through `RENDERSIZE`, the size its pass
/// renders at, and each of its uniforms, which `parameters` feed, a capture; its images through
/// their read functions, the IMPORTED ones loaded from `files`. Returns what it outputs, and a
/// warning for each pass reading a buffer no pass wrote yet this frame. `scene_name` labels its
/// buffers. Its passes' shaders compile on slices of `task`.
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
    let named_buffers = collect_named_buffers(isf, true, &passes);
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
    // Its last field: each pass's own render size feeds it.
    uniforms.add_field(Encoding::Vector2, RENDER_SIZE_FIELD, render_size, None)?;
    for (image, _) in &stages.function_read_levels {
        code_builder.add_function_read(image);
    }

    let reads = stages.function_read_levels.clone();
    let mut fragment = stages.fragment;
    ast::rename_identifiers(&mut fragment, &[("main", USER_MAIN)]);
    let global_initializations = take_global_initializers(&mut fragment)?;
    let glsl = shade_glsl(
        &ast::emit(&fragment),
        &global_initializations,
        &code_builder,
        &uniforms,
    )?;
    let modules = {
        // Each pass's compiles on a slice of its own, all started at once.
        let compiles: Vec<_> = (0..passes.len())
            .map(|pass_index| {
                let glsl = glsl.clone();
                task.cpu(move || {
                    let defines = isf_defines(pass_index, RENDER_SIZE_FIELD);
                    let mut module =
                        glsl_to_naga_module(&glsl, naga::ShaderStage::Fragment, defines)?;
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
        modules
    };

    let imported: HashMap<String, OutputPin<TypedAtConstruction>> =
        load_imported_images(isf, files, graph)?
            .into_iter()
            .collect();
    let mut buffers = NamedBufferReads::new(graph, &named_buffers, &sizes)?;
    let mut warnings = Vec::new();
    let mut output = None;
    let last = passes.len().saturating_sub(1);
    for (pass_index, (pass, module)) in passes.iter().zip(modules).enumerate() {
        // A pass into no buffer before the last renders what nothing reads.
        if pass.TARGET.is_none() && pass_index != last {
            continue;
        }
        let reached = match module
            .functions
            .iter()
            .find(|(_, function)| function.name.as_deref() == Some(SHADE_FUNCTION))
        {
            Some((shade, _)) => functions_reached(&module, shade),
            None => {
                return Err(utils::internal_error!(
                    "an ISF's function has no `{SHADE_FUNCTION}`"
                ));
            }
        };
        let mut pass_reads = Vec::with_capacity(reads.len());
        for (image, levels) in &reads {
            let (producer, filter) = if let Some(producer) = parameters.inputs.get(image) {
                (producer.clone(), SamplerFilter::Linear)
            } else if let Some(producer) = imported.get(image) {
                (producer.clone(), SamplerFilter::Linear)
            } else {
                let is_read = (ImageReadFunction::ALL.iter())
                    .any(|function| reached.contains(&function.name(image)));
                let source = buffers.source_of(
                    graph,
                    (&passes, pass_index),
                    image,
                    is_read,
                    &mut warnings,
                )?;
                (source.into_output_pin(), buffers.filter_of(image)?)
            };
            pass_reads.push(PassRead {
                image,
                levels: *levels,
                filter,
                producer,
            });
        }
        let mut pass_uniforms = uniforms.clone();
        let render_size_field = (pass_uniforms.fields.last_mut())
            .internal_context("an ISF's function captures its render size")?;
        render_size_field.producer = sizes[&render_size_key(pass)].into_output_pin();
        let source_hash = stable_hash_two_strings(&glsl, &pass_index.to_string());
        let stored = match &pass.TARGET {
            Some(target) => Some(foreign_color_convention(
                buffer_format(&passes, target)
                    .internal_context("a pass renders into its TARGET")?,
            )?),
            None => None,
        };
        let function = PassFunction {
            module,
            source_hash,
            uniforms: pass_uniforms,
            reads: pass_reads,
            stored,
        }
        .add_to(graph)?;
        output = Some(match (&pass.TARGET, stored) {
            (None, _) => function,
            (Some(target), stored) => {
                let stored = stored.internal_context("a pass into a TARGET is stored")?;
                let size = sizes[&render_size_key(pass)];
                let label = format!("'{scene_name}' buffer '{target}'");
                let buffer = bake_into_buffer(graph, function, stored, size, label)?;
                buffers.written(graph, &passes, pass_index, buffer)?;
                buffer.into_output_pin()
            }
        });
    }
    let output = output.internal_context("an ISF always has at least one pass")?;
    Ok((output, warnings))
}

/// An image a pass reads through its read functions, from `producer`.
struct PassRead<'a> {
    image: &'a str,
    levels: ReadLevels,
    filter: SamplerFilter,
    producer: OutputPin<TypedAtConstruction>,
}

/// The function of a position of one pass: `module`, its shader lowered from a source of hash
/// `source_hash`, reading `uniforms`' fields as its captures and each of `reads` through its read
/// functions; what it computes stored as `stored` says, where it renders into a buffer.
struct PassFunction<'a> {
    module: naga::Module,
    source_hash: u64,
    uniforms: GlslUniformBlock,
    reads: Vec<PassRead<'a>>,
    stored: Option<Stored>,
}

impl PassFunction<'_> {
    /// Adds it to `graph`. Rendering into a buffer that holds no overshoot, it clamps what it
    /// computes, as its host's attachment does.
    fn add_to(self, graph: &mut HirGraph) -> Result<OutputPin<TypedAtConstruction>> {
        let Self {
            module,
            source_hash,
            uniforms,
            reads,
            stored,
        } = self;
        // Each uniform field a capture, read as a single value of what it stores.
        let captures: Vec<(SlotId, Encoding)> = (uniforms.fields.iter().enumerate())
            .map(|(index, field)| {
                Ok((SlotId::new(format!("isf_capture_{index}"))?, field.encoding))
            })
            .collect::<Result<_>>()?;
        // A pass into a buffer is baked over a frame of the buffer's size.
        let render_size_capture = (uniforms.fields.iter().zip(&captures))
            .find(|(field, _)| field.name == RENDER_SIZE_FIELD)
            .map(|(_, (id, _))| id.as_str())
            .internal_context("the render size is a capture of an ISF's function")?;
        let arguments: String = (captures.iter())
            .map(|(id, _)| format!(", {id}()"))
            .collect();
        let shaded = format!(
            "{SHADE_FUNCTION}(gl_uv_from_scene(position, {render_size_capture}()){arguments})"
        );
        // A colour as it writes `gl_FragColor`: what a foreign shader reads.
        let mut computed = foreign_read_type();
        let returned = match stored {
            Some(stored) if !stored.format().is_float() => {
                computed.encoding = stored.encoding();
                format!("clamp({shaded}, vec4f(0.0), vec4f(1.0))")
            }
            Some(_) | None => shaded,
        };
        let wgsl = format!("fn {FUNCTION}(position: vec2f) -> vec4f {{ return {returned}; }}");
        let read_inputs: Vec<(SlotId, SlotId)> = (0..reads.len())
            .map(|index| {
                Ok((
                    SlotId::new(format!("isf_read_{index}"))?,
                    SlotId::new(format!("isf_read_{index}_size"))?,
                ))
            })
            .collect::<Result<_>>()?;
        let value = |encoding| ValueFunctionType {
            encoding,
            form: Form::Value,
        };
        let inputs = (captures.iter())
            .map(|(id, encoding)| (id.clone(), value(*encoding), InputKind::Ordinary))
            .chain(read_inputs.iter().flat_map(|(function, size)| {
                [
                    (function.clone(), foreign_read_type(), InputKind::Ordinary),
                    (size.clone(), value(Encoding::Vector2), InputKind::Ordinary),
                ]
            }))
            .collect();
        let mut function =
            HirValueFunction::new(wgsl, FUNCTION, computed, inputs, CodeEnvironment::none())?;
        let foreign_reads = (reads.iter().zip(&read_inputs))
            .map(|(read, (function, size))| ForeignImageRead {
                image: read.image.to_owned(),
                levels: read.levels,
                filter: read.filter,
                function: function.clone(),
                size: size.clone(),
            })
            .collect();
        function.set_foreign_code(ForeignCode::new(
            module,
            source_hash,
            SHADE_FUNCTION,
            foreign_reads,
        ))?;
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
        for (read, (function_id, size_id)) in reads.into_iter().zip(read_inputs) {
            let wired = match read.levels {
                ReadLevels::Implicit => read.producer.clone(),
                ReadLevels::Explicit => {
                    let mut filtered = HirFilteredAtLevels::new();
                    filtered.label = Some(format!("'{}'", read.image));
                    filtered.function.connect(read.producer.clone())?;
                    graph.add_node(filtered).into_output_pin()
                }
            };
            function.input_pin(function_id.as_str())?.connect(wired)?;
            let mut size = HirForeignReadSize::new();
            size.function.connect(read.producer)?;
            let size = graph.add_node(size);
            (function.input_pin(size_id.as_str())?).connect(size.into_output_pin())?;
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
    let storage = StorageRequirement::new(
        StorageFormats::One(stored.format()),
        ResolutionSource::FromInput(SlotId::new(RESOLUTION)?),
    );
    let mut bake = HirAsImage::new(
        DataType::COLOR_IMAGE,
        AcceptedEncodings::only(stored.encoding()),
        storage,
    )?;
    bake.label = Some(label);
    bake.image.connect(function)?;
    (bake.resolution.as_mut())
        .internal_context("a bake at the size of its input has a resolution pin")?
        .connect(size);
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

/// The GLSL of the ISF `fragment_code` as a function of a GL normalized coordinate, [`SHADE_FUNCTION`],
/// taking each of `uniforms`' fields as an argument, in order: each a global it sets, as are the
/// globals `code_builder` reads the value INPUTS through, then `isf_FragNormCoord` and
/// `gl_FragCoord`, then the globals `global_initializations` assigns, before running its `main`.
/// It declares the stubs of the read functions `code_builder` lists.
fn shade_glsl(
    fragment_code: &str,
    global_initializations: &str,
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
{read_function_stubs}
{fragment_code}
vec4 {SHADE_FUNCTION}(vec2 uv{parameters}) {{
{field_assignments}
{value_assignments}
    isf_FragNormCoord = uv;
    // Snapped to 1/256 of a pixel, so a pixel's centre is the exact half-integer its host gives,
    // which a position's round trip through the scene frame rounds off: a shader hashing its bits
    // (time_glitch_rgb) depends on it.
    _coollab_frag_coord = vec4(round(uv * RENDERSIZE * 256.0) / 256.0, 0.0, 1.0);
    isf_frag_color = vec4(0.0);
{global_initializations}
    {USER_MAIN}();
    return isf_frag_color;
}}
void main() {{}}
"
    ))
}
