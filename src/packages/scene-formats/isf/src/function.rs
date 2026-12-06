//! A single-pass ISF as a function of a position: its `main` wrapped in a function of the point
//! it shades, which whatever reads it composes into its own shader, procedural unless its reader
//! requires a bake.

use super::compile::{IsfParameters, ParsedStages, determine_passes};
use super::glsl_transforms::apply_image_passes;
use super::inputs::{ISF_BUILTINS, add_isf_variable_inputs};
use super::parse as isf;
use super::shader_code::ShaderCodeBuilder;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirValueFunction, ValueFunctionType};
use compiler::pin::{InputPinGroup, IntoOutputPin, OutputPin, TypedAtConstruction};
use compiler::{CodeEnvironment, GlslUniformBlock, convert_implicitly, glsl_type_of_encoding};
use runtime::operations::prelude::{DataType, DtyImageSize};
use shader_utils::{
    GLSL_VERSION, ast, foreign_read_encoding, glsl_to_naga_module, naga_module_to_wgsl,
};
use slots::{Encoding, Form, InheritedRole, InputKind, LeafType, SlotId, SlotType};
use tasks::TaskContext;
use utils::{OptionExt, Result};

/// The uniform field `RENDERSIZE` reads: the render size, a capture of the function.
const RENDER_SIZE_FIELD: &str = "_coollab_RenderSize";
/// The GLSL function running the ISF's `main` at a GL normalized coordinate, its uniform fields
/// passed as its arguments.
const SHADE_FUNCTION: &str = "coollab_isf_shade";
/// The WGSL function of a position its ValueFunction is.
const FUNCTION: &str = "coollab_isf";
const USER_MAIN: &str = "_isf_user_main";

/// What a function an ISF is computes: a colour as it writes `gl_FragColor`, in sRGB with
/// straight alpha, an overshoot kept.
pub(crate) fn function_type() -> ValueFunctionType {
    ValueFunctionType {
        encoding: foreign_read_encoding(),
        form: Form::IMAGE,
    }
}

/// Whether `isf`, of `stages`, is a function of a position: one pass, rendering into no buffer,
/// with no vertex shader of its own, reading no image - what it reads is all values, which the
/// function captures.
// TODO(ISF) a filter as a function too: the read functions of its images (`HirForeignPass`)
// implemented in the function's own code, by calling the function wired into each.
pub(crate) fn is_a_function(isf: &isf::ParsedIsf, stages: &ParsedStages) -> bool {
    let passes = determine_passes(isf);
    let single_pass = matches!(passes.as_slice(), [pass] if pass.TARGET.is_none());
    let reads_no_image = (isf.header.INPUTS.iter()).all(|input| {
        !matches!(
            input.input_type,
            isf::InputType::Image {}
                | isf::InputType::Audio { .. }
                | isf::InputType::AudioFFT { .. }
        )
    }) && (isf.header.IMPORTED.as_ref())
        .is_none_or(|imported| imported.is_empty());
    single_pass && stages.vertex.is_none() && reads_no_image
}

/// Appends into `graph` the function of a position `isf` is ([`is_a_function`]), of `stages`:
/// `gl_FragCoord` and `isf_FragNormCoord` derived from the position through `RENDERSIZE`, the
/// render size, and each of its uniforms, which `parameters` feed, a capture. Its shader compiles
/// on a slice of `task`.
pub(crate) async fn add_isf_function(
    task: &TaskContext,
    graph: &mut HirGraph,
    stages: ParsedStages,
    isf: &isf::ParsedIsf<'_>,
    parameters: &IsfParameters,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniforms = GlslUniformBlock::new();
    uniforms.add_builtins(&stages.variables_read, ISF_BUILTINS, &parameters.roles)?;
    add_isf_variable_inputs(isf, &parameters.inputs, &mut code_builder, &mut uniforms)?;
    let render_size = (parameters.roles).required::<DtyImageSize>(&InheritedRole::render_size())?;
    uniforms.add_field(Encoding::Vector2, RENDER_SIZE_FIELD, render_size, None)?;

    let mut fragment = stages.fragment;
    apply_image_passes(&mut fragment, &[])?;
    ast::rename_identifiers(&mut fragment, &[("main", USER_MAIN)]);
    let global_initializations = take_global_initializers(&mut fragment);
    let glsl = shade_glsl(
        &ast::emit(&fragment),
        &global_initializations,
        &code_builder,
        &uniforms,
    )?;
    let shade_wgsl = task
        .cpu(move || {
            let mut defines = naga::FastHashMap::default();
            defines.insert("PASSINDEX".to_owned(), "0".to_owned());
            defines.insert("__VERSION__".to_owned(), GLSL_VERSION.to_string());
            defines.insert("RENDERSIZE".to_owned(), RENDER_SIZE_FIELD.to_owned());
            let mut module = glsl_to_naga_module(&glsl, naga::ShaderStage::Fragment, defines)?;
            // A function declares no entry point: the shader composing it does.
            module.entry_points.clear();
            naga_module_to_wgsl(&module)
        })
        .await??;

    // Each uniform field a capture, read as a single value of what it stores.
    let captures: Vec<(SlotId, Encoding)> = (uniforms.fields.iter().enumerate())
        .map(|(index, field)| Ok((SlotId::new(format!("isf_capture_{index}"))?, field.encoding)))
        .collect::<Result<_>>()?;
    let render_size_capture = (uniforms.fields.iter().zip(&captures))
        .find(|(field, _)| field.name == RENDER_SIZE_FIELD)
        .map(|(_, (id, _))| id.as_str())
        .internal_context("the render size is a capture of an ISF's function")?;
    let arguments: String = (captures.iter())
        .map(|(id, _)| format!(", {id}()"))
        .collect();
    let wgsl = format!(
        r"{shade_wgsl}
fn {FUNCTION}(position: vec2f) -> vec4f {{
    // The frame spans y in [-1, 1], and x as the render size's aspect says; GL coordinates
    // span [0, 1] on both, (0, 0) bottom-left.
    let size = {render_size_capture}();
    let uv = vec2f(position.x * size.y / size.x + 1.0, position.y + 1.0) * 0.5;
    return {SHADE_FUNCTION}(uv{arguments});
}}
"
    );
    let mut function = HirValueFunction::new(
        wgsl,
        FUNCTION,
        function_type(),
        (captures.iter())
            .map(|(id, encoding)| {
                let reads = ValueFunctionType {
                    encoding: *encoding,
                    form: Form::Value,
                };
                (id.clone(), reads, InputKind::Ordinary)
            })
            .collect(),
        CodeEnvironment::none(),
    )?;
    for (field, (id, encoding)) in uniforms.fields.into_iter().zip(&captures) {
        // What a uniform would convert (a date into a `vec4`, an enum into an `int`) is
        // converted before the function reads it.
        let producer = if field.taken_value_type == encoding.value_type() {
            field.producer
        } else {
            let stored = DataType::Slot(SlotType::Leaf(LeafType::holding(encoding, Form::Value)));
            convert_implicitly(graph, field.producer, stored)?
        };
        function.input_pin(id.as_str())?.connect(producer)?;
    }
    Ok(graph.add_node(function).into_output_pin())
}

/// Removes the initializer of each global variable `fragment` declares but its constants, and
/// returns the GLSL assigning them, in order. A global initialized from a uniform (`float time =
/// TIME;`) is initialized when its shader starts; in a function, whose uniforms are its arguments,
/// it is once they are set.
fn take_global_initializers(fragment: &mut ast::TranslationUnit) -> String {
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
            assignments += &format!("{name} = {};\n", ast::emit_expression(expression));
            *initializer = None;
        }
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
            assign(name.content.0.as_str(), &mut head.initializer);
        }
        for declarator in &mut list.content.tail {
            let declarator = &mut declarator.content;
            assign(
                declarator.ident.content.ident.content.0.as_str(),
                &mut declarator.initializer,
            );
        }
    }
    assignments
}

/// The GLSL of the ISF `fragment_code` as a function of a GL normalized coordinate, [`SHADE_FUNCTION`],
/// taking each of `uniforms`' fields as an argument, in order: each a global it sets, as are the
/// globals `code_builder` reads the value INPUTS through, then `isf_FragNormCoord` and
/// `gl_FragCoord`, then the globals `global_initializations` assigns, before running its `main`.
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
    Ok(format!(
        "\
#define gl_FragColor isf_frag_color
#define gl_FragCoord _coollab_frag_coord
vec2 isf_FragNormCoord;
vec4 _coollab_frag_coord;
vec4 isf_frag_color;
{uniform_declarations}
{value_declarations}
{fragment_code}
vec4 {SHADE_FUNCTION}(vec2 uv{parameters}) {{
{field_assignments}
{value_assignments}
    isf_FragNormCoord = uv;
    _coollab_frag_coord = vec4(uv * RENDERSIZE, 0.0, 1.0);
    isf_frag_color = vec4(0.0);
{global_initializations}
    {USER_MAIN}();
    return isf_frag_color;
}}
void main() {{}}
"
    ))
}
