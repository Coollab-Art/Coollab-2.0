//! A Shadertoy shader (`mainImage`) as a composite node, [`DtnShadertoy`];
//! not yet a `SceneFormat`.

use compiler::data_graph::{DataNode, TypedDataNode};
use compiler::ir::{
    DtnConstant, DtnConvertTimeToFloat, DtnRenderSize, DtnVariable, IrGraph, UniformProducers,
};
use compiler::pin::{IntoOutputPin, OutputPin, OutputPinSpec};
use runtime::DATE_ID;
use runtime::operations::{
    prelude::{
        DataType, DtyDate, DtyFrameIndex, DtyImage, DtyTime, ShaderType, TimeComponent, TimeUnit,
    },
    wgpu,
};
use utils::{Result, contains_keyword};
use values::prelude::{
    ColorValue, FrameIndexMetadata, FrameIndexValue, TimeMetadata, TimeValue, ValueWithMetadata,
    Vec4Value,
};
use variables::prelude::{NamedVariable, VariableId};

use compiler::convert_to_if_needed;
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
/// a composite node. No declared inputs today (the builtin `iTime`/`iFrame`/...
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
        vec![OutputPinSpec::new("image", DataType::Image)]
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

pub(crate) fn add_builtin_shadertoy_uniforms(
    shader_code: &str,
    id_scope: &str,
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut UniformProducers,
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

    let uses_time = contains_keyword(shader_code, "iTime");
    let uses_timedelta = contains_keyword(shader_code, "iTimeDelta");
    let uses_framerate = contains_keyword(shader_code, "iFrameRate");
    if uses_time || uses_timedelta || uses_framerate {
        let time_variable_id = VariableId::stable("Time", id_scope, "TIME");
        let time = graph.add_node(DtnVariable::<DtyTime>::new(
            time_variable_id,
            NamedVariable {
                name: "Time".to_owned(),
                value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
            },
        ));
        if uses_time {
            let mut convert = DtnConvertTimeToFloat::new(TimeComponent::Time, TimeUnit::Seconds);
            convert.time.connect(time);
            let producer = graph.add_node(convert);
            add_builtin_uniform(
                code_builder,
                uniforms,
                ShaderType::Float,
                "iTime",
                producer,
                graph,
            )?;
        }
        if uses_timedelta {
            let mut convert =
                DtnConvertTimeToFloat::new(TimeComponent::DeltaTime, TimeUnit::Seconds);
            convert.time.connect(time);
            let producer = graph.add_node(convert);
            add_builtin_uniform(
                code_builder,
                uniforms,
                ShaderType::Float,
                "iTimeDelta",
                producer,
                graph,
            )?;
        }
        if uses_framerate {
            // TODO(Time) FrameRate is parked as a stopgap TimeComponent; a
            // focused Time pass should give it its own derived-value node.
            let mut convert =
                DtnConvertTimeToFloat::new(TimeComponent::FrameRate, TimeUnit::Seconds);
            convert.time.connect(time);
            let producer = graph.add_node(convert);
            add_builtin_uniform(
                code_builder,
                uniforms,
                ShaderType::Float,
                "iFrameRate",
                producer,
                graph,
            )?;
        }
    }

    if contains_keyword(shader_code, "iFrame") {
        let frame_index_variable_id = VariableId::stable("FrameIndex", id_scope, "FRAMEINDEX");
        let producer = graph.add_node(DtnVariable::<DtyFrameIndex>::new(
            frame_index_variable_id,
            NamedVariable {
                name: "Frame Index".to_owned(),
                value: ValueWithMetadata::FrameIndex(
                    FrameIndexValue::ZERO,
                    FrameIndexMetadata::default(),
                ),
            },
        ));
        add_builtin_uniform(
            code_builder,
            uniforms,
            ShaderType::Int,
            "iFrame",
            producer,
            graph,
        )?;
    }

    if contains_keyword(shader_code, "iDate") {
        let producer = graph.add_node(DtnVariable::<DtyDate>::new_ambient(VariableId(
            DATE_ID.to_owned(),
        )));
        add_builtin_uniform(
            code_builder,
            uniforms,
            ShaderType::Vec4,
            "iDate",
            producer,
            graph,
        )?;
    }
    if contains_keyword(shader_code, "iMouse") {
        let producer = graph.add_node(DtnConstant::new(Vec4Value::new(0., 0., 0., 0.)));
        add_builtin_uniform(
            code_builder,
            uniforms,
            ShaderType::Vec4,
            "iMouse",
            producer,
            graph,
        )?;
    }

    // if contains_keyword(shader_code, "iResolution")
    {
        // Always add iResolution because we need it to flip Y // TODO(Shadertoy) Is this still true ?
        // The `vec2` field type drives an `ImageSize -> Vec2` convert at wiring.
        let render_size = graph.add_node(DtnRenderSize);
        add_builtin_uniform(
            code_builder,
            uniforms,
            ShaderType::Vec2, // TODO(Shadertoy) should be a vec3, with z as the pixel aspect ratio (usually 1)
            "iResolution",
            render_size,
            graph,
        )?;
    }
    Ok(())
}

/// Declares the UBO field (in the shader source) and records the producer that
/// feeds it. A producer whose authoring type isn't the one `shader_type` is fed
/// by gets an explicit `DtnConvertTo` inserted here (e.g. a `FrameIndex`
/// feeding an `int`).
fn add_builtin_uniform(
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut UniformProducers,
    shader_type: ShaderType,
    name: &str,
    producer: impl IntoOutputPin,
    graph: &mut IrGraph,
) -> Result<()> {
    code_builder.add_ubo_fields(&format!("{shader_type} {name};\n"));
    let producer = convert_to_if_needed(graph, producer, shader_type.authoring_data_type())?;
    uniforms.push((name.to_owned(), producer));
    Ok(())
}

#[derive(Default)]
// TODO(Shadertoy) this struct is currently duplicated with ISF
pub(crate) struct ShaderCodeBuilder {
    ubo_fields: String,
}

impl ShaderCodeBuilder {
    fn add_ubo_fields(&mut self, line: &str) {
        self.ubo_fields += line;
    }

    fn build(self, fragment_code: &str) -> Result<String> {
        let ubo_fields = &self.ubo_fields;

        let ubo_declaration = if self.ubo_fields.is_empty() {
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
        let fragment = format!(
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
        );

        Ok(fragment)
    }
}

impl TypedDataNode for DtnShadertoy {
    type Outputs = Result<OutputPin<DtyImage>>;
    /// Compiles the Shadertoy GLSL and appends the fullscreen pass rendering it.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        // Parse once and apply the foreign-GLSL fixes.
        let fragment_unit =
            parse_and_adapt_shadertoy_glsl(&self.shader_code, naga::ShaderStage::Fragment)?;

        let id_scope = "some_shadertoy"; // TODO(Shadertoy) every Shadertoy shares this scope, so their iTime/iFrame variables collide; give DtnShadertoy a real one

        let fragment_code = ast::emit(&fragment_unit);

        let mut code_builder = ShaderCodeBuilder::default();
        let mut uniforms = UniformProducers::new();
        add_builtin_shadertoy_uniforms(
            &fragment_code, // TODO(Shadertoy) can receive the ast, don't re-convert to glsl code
            id_scope,
            &mut code_builder,
            &mut uniforms,
            graph,
        )?;

        let shader_code = code_builder.build(&fragment_code)?;

        let fragment_module = glsl_to_naga_module(
            &shader_code,
            naga::ShaderStage::Fragment,
            Default::default(),
        )?;
        // TODO(Shadertoy) debug option to print the graph and surface the output

        // The composite reflects the same UBO block out of the fragment WGSL and
        // builds it, so each `uniforms` producer connects to its field by name.
        // TODO(Shadertoy) switch the shader code from WGSL to ShaderSource::Naga (or keep
        // GLSL) once our naga fork is bumped to match wgpu's naga version, so we
        // don't force a naga dependency on other runtimes and avoid the WGSL roundtrip.
        let mut pass =
            DtnFullscreenPass::new(&naga_module_to_wgsl(&fragment_module)?, COLOR_FORMAT)?;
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
        for (field, producer) in uniforms {
            pass.input_pin(&field)?.connect(producer)?;
        }
        graph.add_node(pass)
    }
}
