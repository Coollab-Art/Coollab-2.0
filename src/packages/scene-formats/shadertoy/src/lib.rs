//! A Shadertoy shader (`mainImage`) as a node, [`DtnShadertoy`], a call of
//! the shader compiled with the graph; not yet a `SceneFormat`.

use compiler::data_graph::{DataNode, TypedDataNode};
use compiler::image::rendered_image_slot;
use compiler::ir::{DtnCall, DtnConstant, DtnParameterDyn, IrGraph, codegen};
use compiler::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use compiler::{BuiltinUniform, Callee, GlslUniformBlock, reads_builtin, role_input};
use runtime::operations::{
    Module,
    prelude::{DataType, DtyImage, DtyImageSize},
    wgpu,
};
use slots::prelude::{ColorValue, Vector4Value};
use slots::{ColorSpace, InputSlot, Interface, Role};
use slots::{Encoding, FloatWidth};
use std::sync::Arc;
use tasks::TaskContext;
use utils::{Error, OptionExt, Result, contains_keyword};

use compiler::gpu_helpers::{DtnFullscreenPass, DtnInitialColorAttachment};
use glsl_utils::{
    ForeignGlslFixes, VaryingRewrite, apply_foreign_glsl_fixes, ast, glsl_to_naga_module,
    naga_module_to_wgsl,
};

/// The uniform block the Shadertoy codegen declares. Emitted into the GLSL, then
/// reflected back out of the compiled fragment by `DtnFullscreenPass`,
/// which turns each field into a pin the uniform producers connect to by name.
const UBO_NAME: &str = "_coollab_UniformBufferObject";
const BIND_GROUP_INDEX: u32 = 0;
const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// A Shadertoy-style shader (a `mainImage(out vec4, in vec2)` GLSL fragment) as
/// a node: its pins are the roles it reads (the render size, the date for
/// `iDate`), which its graph forwards (the builtin `iTime`/`iFrame`/...
/// uniforms are still blackboard variables); one image output.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnShadertoy {
    label: String,
    shader_code: String,
    roles: Vec<InputPin<TypedAtConstruction>>,
}

impl DtnShadertoy {
    pub fn new(shader_code: impl Into<String>) -> Self {
        let shader_code = shader_code.into();
        Self {
            label: "Shadertoy".to_owned(),
            roles: roles_read(&shader_code)
                .iter()
                .filter_map(role_input)
                .collect(),
            shader_code,
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::IMAGE)]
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

/// The inherited roles the shader reads: it always renders at the render
/// size, and reads the date through `iDate`. Its compile declares one
/// parameter per role, in this order.
fn roles_read(shader_code: &str) -> Vec<Role> {
    let mut roles = vec![Role::RenderSize {
        for_outputs: Vec::new(),
    }];
    if reads_builtin(shader_code, "iDate") {
        roles.push(Role::CurrentDate);
    }
    roles
}

fn add_builtin_shadertoy_uniforms(
    shader_code: &str,
    id_scope: &str,
    render_size: OutputPin<DtyImageSize>,
    current_date: Option<OutputPin<TypedAtConstruction>>,
    uniform_block: &mut GlslUniformBlock,
    graph: &mut IrGraph,
) -> Result<()> {
    // Comments have already been stripped, so any keyword we see is genuinely used by the shader.
    // TODO(Shadertoy) by-name match, not scope-aware: a user variable named iTime/iFrame/iDate
    // would spuriously emit the builtin uniform. Fixing needs AST scope analysis (a naive
    // AST identifier scan has the same false positive); doesn't occur in real Shadertoy shaders.
    // See `79-GLSL AST.md`.

    // TODO(Shadertoy) support all these inputs:
    // uniform float     iChannelTime[4];       // channel playback time (in seconds)
    // uniform vec3      iChannelResolution[4]; // channel resolution (in pixels)
    // uniform vec4      iMouse;                // mouse pixel coords. xy: current (if MLB down), zw: click
    // uniform samplerXX iChannel0..3;          // input channel. XX = 2D/Cube
    // uniform float     iSampleRate;           // sound sample rate (i.e., 44100)

    uniform_block.add_builtins(
        graph,
        shader_code,
        &[
            (BuiltinUniform::Time, "iTime"),
            (BuiltinUniform::TimeDelta, "iTimeDelta"),
            (BuiltinUniform::FrameRate, "iFrameRate"),
            (BuiltinUniform::FrameIndex, "iFrame"),
            (BuiltinUniform::Date, "iDate"),
        ],
        id_scope,
        current_date,
    )?;

    if contains_keyword(shader_code, "iMouse") {
        let producer = graph.add_node(DtnConstant::new(Vector4Value::new(0., 0., 0., 0.)));
        uniform_block.add_field(
            graph,
            Encoding::Vector4(FloatWidth::F32),
            "iMouse",
            producer,
        )?;
    }

    // if contains_keyword(shader_code, "iResolution")
    {
        // Always add iResolution because we need it to flip Y // TODO(Shadertoy) Is this still true ?
        // The `vec2` field type drives an `ImageSize -> Vec2` convert at wiring.
        uniform_block.add_field(
            graph,
            Encoding::Vector2(FloatWidth::F32), // TODO(Shadertoy) should be a vec3, with z as the pixel aspect ratio (usually 1)
            "iResolution",
            render_size,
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
    type Outputs = Result<OutputPin<DtyImage>>;
    /// Appends a call of the shader, compiled with the graph: its GLSL
    /// compiles on a slice of the task compiling it, not here.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        let shader_code: Arc<str> = self.shader_code.into();
        let callee = Callee::new("the Shadertoy shader", None, move |task| {
            let shader_code = shader_code.clone();
            Box::pin(async move { compile(&shader_code, task).await })
        });
        // Shadertoy shaders output display colours, which an 8-bit target
        // stores as they come.
        let (image_type, encoding) = rendered_image_slot(COLOR_FORMAT, ColorSpace::Srgb)?;
        let mut interface = Interface::image_generator(image_type, Some(encoding))?;
        for pin in &self.roles {
            let role = pin
                .role
                .clone()
                .internal_context("a Shadertoy's pin plays a role")?;
            interface.inputs.push(
                InputSlot::of_inherited_role(role)
                    .internal_context("a Shadertoy reads inherited roles")?,
            );
        }
        let mut call = DtnCall::new(self.label, &interface, callee)?;
        for pin in &self.roles {
            call.input_pin(&pin.name)?
                .connect(pin.require_producer()?)?;
        }
        graph.add_node(call).try_typed()
    }
}

/// `shader_code` compiled to a module of its own: the fullscreen pass
/// rendering it, its GLSL compiled on a slice of `task`.
async fn compile(shader_code: &str, task: &TaskContext) -> Result<(Module, Vec<Error>)> {
    let id_scope = "some_shadertoy"; // TODO(Shadertoy) every Shadertoy shares this scope, so their iTime/iFrame variables collide; give DtnShadertoy a real one
    let mut graph = IrGraph::new();
    // Its parameters, one per role it reads, in `roles_read`'s order.
    let mut render_size = None;
    let mut current_date = None;
    for (index, role) in roles_read(shader_code).into_iter().enumerate() {
        let data_type = DataType::Slot(
            role.inherited_type()
                .internal_context("a Shadertoy reads inherited roles")?,
        );
        let producer =
            graph.add_node(DtnParameterDyn::new(index, data_type).with_role(role.clone()));
        match role {
            Role::RenderSize { .. } => render_size = Some(producer.try_typed()?),
            _ => current_date = Some(producer),
        }
    }
    let render_size = render_size.internal_context("a Shadertoy reads the render size")?;
    let (fragment_shader, uniform_block) = {
        // Parse once and apply the foreign-GLSL fixes.
        let fragment_unit =
            parse_and_adapt_shadertoy_glsl(shader_code, naga::ShaderStage::Fragment)?;
        let fragment_code = ast::emit(&fragment_unit);
        let mut uniform_block = GlslUniformBlock::new();
        add_builtin_shadertoy_uniforms(
            &fragment_code, // TODO(Shadertoy) can receive the ast, don't re-convert to glsl code
            id_scope,
            render_size,
            current_date,
            &mut uniform_block,
            &mut graph,
        )?;
        (
            shadertoy_fragment(&uniform_block.declarations, &fragment_code),
            uniform_block,
        )
    };

    // TODO(Shadertoy) switch the shader code from WGSL to ShaderSource::Naga (or keep
    // GLSL) once our naga fork is bumped to match wgpu's naga version, so we
    // don't force a naga dependency on other runtimes and avoid the WGSL roundtrip.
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

    // The composite reflects the same UBO block out of the fragment WGSL and
    // builds it, so each `uniform_block` producer connects to its field by name.
    let mut pass = DtnFullscreenPass::new(&fragment_wgsl, COLOR_FORMAT)?;
    pass.label = Some(format!("'{id_scope}'"));
    let color_attachment = {
        let mut attachment = DtnInitialColorAttachment::new(COLOR_FORMAT);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
        graph.add_node(attachment)?
    };
    pass.color_attachment.connect(color_attachment);
    for (field, producer) in uniform_block.producers {
        pass.input_pin(&field)?.connect(producer)?;
    }
    let image = graph.add_node(pass)?;
    graph.set_output(image);
    codegen(graph, task).await
}
