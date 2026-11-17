//! A Shadertoy shader (`mainImage`) as a node, [`DtnShadertoy`], a call of
//! the shader compiled with the graph; not yet a `SceneFormat`.

use compiler::data_graph::{DataNode, TypedDataNode};
use compiler::ir::{DtnCall, DtnConstant, DtnRenderSize, IrGraph, codegen};
use compiler::pin::{OutputPin, OutputPinSpec};
use compiler::{BuiltinUniform, Callee, GlslUniformBlock};
use runtime::operations::{
    Module,
    prelude::{DataType, DtyImage, IMAGE_SLOT_TYPE},
    wgpu,
};
use slots::prelude::{ColorValue, Vector4Value};
use slots::{ArchetypePart, Interface, OutputSlot, OutputSlotContract, Role, SlotId};
use slots::{Encoding, FloatWidth};
use std::sync::Arc;
use tasks::TaskContext;
use utils::{Error, Result, contains_keyword};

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
/// a node. No declared inputs today (the builtin `iTime`/`iFrame`/...
/// uniforms become blackboard variables); one image output.
#[derive(Debug, Clone, DataNode)]
pub struct DtnShadertoy {
    label: String,
    shader_code: String,
}

impl DtnShadertoy {
    pub fn new(shader_code: impl Into<String>) -> Self {
        Self {
            label: "Shadertoy".to_owned(),
            shader_code: shader_code.into(),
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

fn add_builtin_shadertoy_uniforms(
    shader_code: &str,
    id_scope: &str,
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
        let render_size = graph.add_node(DtnRenderSize);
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
        let interface = Interface {
            inputs: Vec::new(),
            outputs: vec![OutputSlot::new(
                OutputSlotContract::new(SlotId::normalized_from("image"), IMAGE_SLOT_TYPE, None)
                    .with_role(Role::Archetype(ArchetypePart::GeneratorOutput)),
            )],
        };
        graph
            .add_node(DtnCall::new(self.label, &interface, callee)?)
            .try_typed()
    }
}

/// `shader_code` compiled to a module of its own: the fullscreen pass
/// rendering it, its GLSL compiled on a slice of `task`.
async fn compile(shader_code: &str, task: &TaskContext) -> Result<(Module, Vec<Error>)> {
    let id_scope = "some_shadertoy"; // TODO(Shadertoy) every Shadertoy shares this scope, so their iTime/iFrame variables collide; give DtnShadertoy a real one
    let mut graph = IrGraph::new();
    let (fragment_shader, uniform_block) = {
        // Parse once and apply the foreign-GLSL fixes.
        let fragment_unit =
            parse_and_adapt_shadertoy_glsl(shader_code, naga::ShaderStage::Fragment)?;
        let fragment_code = ast::emit(&fragment_unit);
        let mut uniform_block = GlslUniformBlock::new();
        add_builtin_shadertoy_uniforms(
            &fragment_code, // TODO(Shadertoy) can receive the ast, don't re-convert to glsl code
            id_scope,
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
    let render_size = graph.add_node(DtnRenderSize);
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
