//! A Shadertoy shader (`mainImage`) as a DataNode, [`DtnShadertoy`], a call of
//! the shader compiled with the graph; not yet a `SceneFormat`.

use compiler::data_graph::{DataGraph, DataNode, ErasedDataNode, TypedDataNode};
use compiler::image::rendered_image_slot;
use compiler::ir::{DtnCall, DtnConstant, IrGraph, UpdateRate};
use compiler::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use compiler::{
    BuiltinUniform, Callee, GlslUniformBlock, RoleProducers, builtin_roles_read,
    connect_role_inputs, role_input,
};
use runtime::encoding_of_format;
use runtime::operations::{
    prelude::{DataType, DtyColorImage, DtyImageSize},
    wgpu,
};
use slots::prelude::{ColorValue, Vector4Value};
use slots::{
    AcceptedRange, Accepts, AlphaEncoding, AlphaRemoval, BoundTypes, ColorAccepts, ColorParts,
    ColorSpace, Encoding, FloatWidth, NormalizedWidth, Part, Produces, RadianceToColor,
};
use slots::{InheritedRole, InputSlot, Interface, Role};
use std::collections::HashSet;
use std::sync::Arc;
use tasks::TaskContext;
use utils::Result;

use compiler::gpu_helpers::{DtnFullscreenPass, DtnInitialColorAttachment, TextureReads};
use shader_utils::{
    ForeignGlslFixes, VaryingRewrite, apply_foreign_glsl_fixes, ast, glsl_to_naga_module,
    naga_module_to_wgsl, unshadowed_variables_read,
};

/// The uniform block the Shadertoy codegen declares. Emitted into the GLSL, then
/// reflected back out of the compiled fragment by `DtnFullscreenPass`,
/// which turns each field into a pin the uniform producers connect to by name.
const UBO_NAME: &str = "_coollab_UniformBufferObject";
const BIND_GROUP_INDEX: u32 = 0;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The builtins a Shadertoy reads, by their Shadertoy names.
const SHADERTOY_BUILTINS: &[(BuiltinUniform, &str)] = &[
    (BuiltinUniform::Time, "iTime"),
    (BuiltinUniform::TimeDelta, "iTimeDelta"),
    (BuiltinUniform::FrameRate, "iFrameRate"),
    (BuiltinUniform::FrameIndex, "iFrame"),
    (BuiltinUniform::Date, "iDate"),
];

/// A Shadertoy-style shader (a `mainImage(out vec4, in vec2)` GLSL fragment) as
/// a DataNode: its pins are the roles it reads (the render size, the date for
/// `iDate`, the clock for `iTime`/`iFrame`/...), which its graph forwards;
/// one image output.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnShadertoy {
    label: String,
    shader_code: String,
    role_inputs: Vec<InputPin<TypedAtConstruction>>,
}

impl DtnShadertoy {
    /// Errors when `shader_code` does not parse: its pins depend on what it
    /// reads.
    pub fn new(shader_code: impl Into<String>) -> Result<Self> {
        let shader_code = shader_code.into();
        Ok(Self {
            label: "Shadertoy".to_owned(),
            role_inputs: roles_read(&variables_read(&shader_code)?)
                .iter()
                .map(role_input)
                .collect(),
            shader_code,
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::COLOR_IMAGE)]
    }
}

fn parse_and_adapt_shadertoy_glsl(
    raw_code: &str,
    stage: naga::ShaderStage,
) -> Result<ast::TranslationUnit> {
    let mut translation_unit = ast::parse(raw_code)?;

    apply_foreign_glsl_fixes(
        &mut translation_unit,
        stage,
        ForeignGlslFixes {
            opengl_to_vulkan: true,
            rewrite_varyings: VaryingRewrite::Skip,
            strip_unknown_uniforms: true,
            flip_y: true,
        },
    )?;

    Ok(translation_unit)
}

/// The variables the shader reads that it does not declare: the builtins
/// (`iTime`, `iDate`...) its host provides.
fn variables_read(shader_code: &str) -> Result<HashSet<String>> {
    let fragment_unit = parse_and_adapt_shadertoy_glsl(shader_code, naga::ShaderStage::Fragment)?;
    Ok(unshadowed_variables_read(&fragment_unit))
}

/// The inherited roles the shader reads: it always renders at the render
/// size, and its builtins read theirs (the date through `iDate`).
fn roles_read(variables_read: &HashSet<String>) -> Vec<InheritedRole> {
    let mut roles = vec![InheritedRole::render_size()];
    roles.extend(builtin_roles_read(variables_read, SHADERTOY_BUILTINS));
    roles
}

/// A shader reading `roles`: one input per role, the image it renders out.
fn interface_of(roles: impl IntoIterator<Item = InheritedRole>) -> Result<Interface> {
    // Shadertoy shaders output `Color`s, which an 8-bit target stores as
    // they come.
    // TODO(Shadertoy) a shader reading channels renders in their join, as an
    // ISF filter does
    let (image_type, encoding) = rendered_image_slot(COLOR_FORMAT)?;
    let mut interface = Interface::image_generator(image_type, Produces::Fixed(encoding))?;
    for role in roles {
        interface.inputs.push(InputSlot::of_inherited_role(role));
    }
    Ok(interface)
}

fn add_builtin_shadertoy_uniforms(
    variables_read: &HashSet<String>,
    roles: &RoleProducers,
    uniform_block: &mut GlslUniformBlock,
    graph: &mut DataGraph,
) -> Result<()> {
    // TODO(Shadertoy) support all these inputs:
    // uniform float     iChannelTime[4];       // channel playback time (in seconds)
    // uniform vec3      iChannelResolution[4]; // channel resolution (in pixels)
    // uniform vec4      iMouse;                // mouse pixel coords. xy: current (if MLB down), zw: click
    // uniform samplerXX iChannel0..3;          // input channel. XX = 2D/Cube
    // uniform float     iSampleRate;           // sound sample rate (i.e., 44100)

    uniform_block.add_builtins(variables_read, SHADERTOY_BUILTINS, roles)?;

    if variables_read.contains("iMouse") {
        let producer = graph.add_node(DtnConstant::new(Vector4Value::new(0., 0., 0., 0.)));
        uniform_block.add_field(Encoding::Vector4(FloatWidth::F32), "iMouse", producer, None)?;
    }

    // if contains_keyword(shader_code, "iResolution")
    {
        // Always add iResolution because we need it to flip Y // TODO(Shadertoy) Is this still true ?
        // Its `vec2` stores the `ImageSize`, which the compiler converts.
        uniform_block.add_field(
            Encoding::Vector2(FloatWidth::F32), // TODO(Shadertoy) should be a vec3, with z as the pixel aspect ratio (usually 1)
            "iResolution",
            roles.required::<DtyImageSize>(&InheritedRole::render_size())?,
            None,
        )?;
    }
    Ok(())
}

/// The fragment shader running `fragment_code`'s `mainImage`, reading the
/// uniform block declaring `ubo_fields`.
fn shadertoy_fragment(ubo_fields: &str, fragment_code: &str) -> String {
    let ubo_declaration = if ubo_fields.is_empty() {
        String::new()
    } else {
        format!(
            r"
layout (set = {BIND_GROUP_INDEX}, binding = 0) uniform {UBO_NAME} {{
    {ubo_fields}
}};"
        )
    };

    // HACK(Shadertoy) Redefine gl_FragCoord to flip Y so it matches the OpenGL convention that Shadertoy shaders expect
    format!(
        "\
out vec4 _coollab_OutColor;
#define gl_FragCoord vec4(gl_FragCoord.x, iResolution.y - gl_FragCoord.y, gl_FragCoord.zw) // TODO(Shadertoy) TODO(ISF) Do we really need this hack ? Can't we just flip the image afterwards or something?
{ubo_declaration}
{fragment_code}
void main()
{{
  mainImage(_coollab_OutColor, gl_FragCoord.xy);
  _coollab_OutColor.a = 1.;
}}
"
    )
}

impl TypedDataNode for DtnShadertoy {
    type Outputs = Result<OutputPin<DtyColorImage>>;
    /// Appends a call of the shader, compiled with the graph: its GLSL
    /// compiles on a slice of the task building it, not here.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyColorImage>> {
        let roles = self
            .role_inputs
            .iter()
            .filter_map(|pin| pin.role.as_ref().and_then(Role::inherited).cloned());
        let interface = interface_of(roles)?;
        let shader_code: Arc<str> = self.shader_code.into();
        let callee = Callee::new("the Shadertoy shader", None, move |task| {
            let shader_code = shader_code.clone();
            Box::pin(async move {
                let graph: Box<dyn ErasedDataNode> =
                    Box::new(build_graph(&shader_code, task).await?);
                Ok((graph, Vec::new()))
            })
        });
        let mut call = DtnCall::new(
            self.label,
            &interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )?;
        // Its own role pins, passed on to the call's.
        connect_role_inputs(&mut call, |role| {
            self.role_inputs
                .iter()
                .find(|input| input.plays(role))?
                .producer()
        })?;
        graph.add_node(call).output_pin()?.try_typed()
    }
}

/// The graph of `shader_code`, which the compiler compiles as a unit of its
/// own: the fullscreen pass rendering it, its GLSL compiled on a slice of
/// `task`, to reflect what it binds.
async fn build_graph(shader_code: &str, task: &TaskContext) -> Result<DataGraph> {
    let scene_name = "some_shadertoy"; // TODO(Shadertoy) every Shadertoy's pass is labelled alike; give DtnShadertoy a name
    let mut graph = DataGraph::new();
    // Parse once and apply the foreign-GLSL fixes.
    let fragment_unit = parse_and_adapt_shadertoy_glsl(shader_code, naga::ShaderStage::Fragment)?;
    let variables_read = unshadowed_variables_read(&fragment_unit);
    // Its parameters, one per role it reads.
    let (_, roles) = graph.declare_parameters(
        &interface_of(roles_read(&variables_read))?.inputs,
        &BoundTypes::default(),
    )?;
    let render_size = roles.required::<DtyImageSize>(&InheritedRole::render_size())?;
    let (fragment_shader, uniform_block) = {
        let fragment_code = ast::emit(&fragment_unit);
        let mut uniform_block = GlslUniformBlock::new();
        add_builtin_shadertoy_uniforms(&variables_read, &roles, &mut uniform_block, &mut graph)?;
        (
            shadertoy_fragment(&uniform_block.declarations, &fragment_code),
            uniform_block,
        )
    };

    // TODO(Shadertoy) avoid the WGSL roundtrip once our naga fork matches wgpu's naga
    // version: hand the runtime the GLSL, for its `create_shader_module` to lower
    // and check, which keeps a source wgpu can show in errors and graphics debuggers
    // (a `ShaderSource::Naga` module has none).
    let fragment_wgsl = task
        .cpu(move || {
            let fragment_module = glsl_to_naga_module(
                &fragment_shader,
                naga::ShaderStage::Fragment,
                Default::default(),
            )?;
            naga_module_to_wgsl(&fragment_module)
        })
        .await??;
    // TODO(Shadertoy) debug option to print the graph and surface the output

    // A Shadertoy reads the raw values of its channels, as WebGL uploads them.
    let texture_reads = TextureReads::All(Accepts::Color(ColorAccepts {
        color: Some(ColorParts {
            spaces: Part::List(vec![ColorSpace::Srgb]),
            alphas: Part::List(vec![AlphaEncoding::Straight]),
            widths: Part::List(vec![
                NormalizedWidth::U8,
                NormalizedWidth::U16,
                NormalizedWidth::F16,
                NormalizedWidth::F32,
            ]),
            range: AcceptedRange::Overshoot,
        }),
        radiance: None,
        alpha_removal: AlphaRemoval::default(),
        radiance_to_color: RadianceToColor::default(),
    }));
    // The composite reflects the same UBO block out of the fragment WGSL and
    // builds it, so each `uniform_block` producer connects to its field by name.
    let mut pass = DtnFullscreenPass::new(&fragment_wgsl, COLOR_FORMAT, texture_reads)?;
    pass.label = Some(format!("'{scene_name}'"));
    let color_attachment = {
        let mut attachment = DtnInitialColorAttachment::new(encoding_of_format(COLOR_FORMAT)?)?;
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
        graph.add_node(attachment)
    };
    pass.color_attachment.connect(color_attachment);
    pass.connect_uniform_block(uniform_block)?;
    let image = graph.add_node(pass);
    graph.set_output(image);
    Ok(graph)
}
