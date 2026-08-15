use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{
    DtnConstant, DtnConvertTimeToFloat, DtnRenderPass, DtnRenderPipeline, DtnRenderSize,
    DtnShaderModule, DtnUniformBuffer, DtnVariable, IrGraph, UniformProducers,
};
use crate::pin::{IntoOutputPin, OutputPin, OutputPinSpec};
use runtime::operations::{
    prelude::{
        DataType, DtyDate, DtyFrameIndex, DtyImage, DtyTime, DtyUniformBuffer, ShaderStage,
        TimeComponent, TimeUnit,
    },
    wgpu,
};
use std::sync::LazyLock;
use utils::{Error, Result, contains_keyword};
use values::prelude::{
    ColorValue, FrameIndexMetadata, FrameIndexValue, TimeMetadata, TimeValue, UintValue,
    ValueWithMetadata, Vec4Value,
};
use variables::prelude::{NamedVariable, VariableId};

use crate::convert::convert_to_if_needed;
use crate::glsl::{
    ForeignGlslFixes, VaryingRewrite, apply_foreign_glsl_fixes, ast, data_type_of_glsl_type,
    glsl_to_naga_module, naga_module_to_wgsl,
};
use crate::gpu_helpers::DtnInitialColorAttachment;
use crate::shader_interface::BindGroupLayouts;
use crate::shader_interface::{reflect_bind_group_layouts, reflect_ubo_layout};

/// The uniform block the Shadertoy codegen declares - emitted into the GLSL and
/// reflected back by that name (`reflect_ubo_layout`).
const UBO_NAME: &str = "_coollab_UniformBufferObject";
const BIND_GROUP_INDEX: u32 = 0;

// TODO(ISF) switch the shader code from WGSL to ShaderSource::Naga (or keep
// GLSL) once our naga fork is bumped to match wgpu's naga version, so we
// don't force a naga dependency on other runtimes and avoid the WGSL roundtrip.
const VERTEX_WGSL: &str = include_str!("./vertex.wgsl");

/// [`VERTEX_WGSL`] parsed once for the process rather than once per Shadertoy -
/// the source is a constant, so every parse would produce the same module.
static VERTEX_MODULE: LazyLock<std::result::Result<naga::Module, String>> = LazyLock::new(|| {
    naga::front::wgsl::parse_str(VERTEX_WGSL)
        .map_err(|error| format!("failed to parse the Shadertoy vertex shader: {error}"))
});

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

    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::Image)]
    }
}

fn parse_and_adapt_shadertoy_glsl(
    raw_code: &str,
    stage: naga::ShaderStage,
) -> Result<ast::TranslationUnit> {
    let mut translation_unit =
        ast::parse(raw_code).map_err(|error| -> Error { format!("{error}").into() })?;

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

struct ShaderCodeBuildOutput {
    code_builder: ShaderCodeBuilder,
    uniforms: UniformProducers,
}

fn build_shader_code(
    combined_code: &str,
    graph_desc: &mut IrGraph,
    isf_name: &str,
) -> Result<ShaderCodeBuildOutput> {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniforms = UniformProducers::new();

    add_builtin_shadertoy_uniforms(
        combined_code,
        isf_name,
        &mut code_builder,
        &mut uniforms,
        graph_desc,
    )?;

    Ok(ShaderCodeBuildOutput {
        code_builder,
        uniforms,
    })
}

pub(super) fn add_builtin_shadertoy_uniforms(
    shader_code: &str,
    isf_name: &str,
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut UniformProducers,
    graph_desc: &mut IrGraph,
) -> Result<()> {
    // Comments have already been stripped, so any keyword we see is genuinely used by the shader.
    // TODO(ISF) by-name match, not scope-aware: a user variable named TIME/FRAMEINDEX/DATE
    // would spuriously emit the builtin uniform. Fixing needs AST scope analysis (a naive
    // AST identifier scan has the same false positive); doesn't occur in real ISF shaders.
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
        let time_var_id = VariableId::stable("Time", isf_name, "TIME");
        let time = graph_desc.add_node(DtnVariable::<DtyTime>::new(
            time_var_id,
            NamedVariable {
                name: "Time".to_owned(),
                value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
            },
        ));
        if uses_time {
            let mut convert = DtnConvertTimeToFloat::new(TimeComponent::Time, TimeUnit::Seconds);
            convert.time.connect(time);
            let producer = graph_desc.add_node(convert);
            add_builtin_uniform(
                code_builder,
                uniforms,
                "float",
                "iTime",
                producer,
                graph_desc,
            )?;
        }
        if uses_timedelta {
            let mut convert =
                DtnConvertTimeToFloat::new(TimeComponent::DeltaTime, TimeUnit::Seconds);
            convert.time.connect(time);
            let producer = graph_desc.add_node(convert);
            add_builtin_uniform(
                code_builder,
                uniforms,
                "float",
                "iTimeDelta",
                producer,
                graph_desc,
            )?;
        }
        if uses_framerate {
            // TODO(Time) FrameRate is parked as a stopgap TimeComponent; a
            // focused Time pass should give it its own derived-value node.
            let mut convert =
                DtnConvertTimeToFloat::new(TimeComponent::FrameRate, TimeUnit::Seconds);
            convert.time.connect(time);
            let producer = graph_desc.add_node(convert);
            add_builtin_uniform(
                code_builder,
                uniforms,
                "float",
                "iFrameRate",
                producer,
                graph_desc,
            )?;
        }
    }

    if contains_keyword(shader_code, "iFrame") {
        let frame_index_var_id = VariableId::stable("FrameIndex", isf_name, "FRAMEINDEX");
        let producer = graph_desc.add_node(DtnVariable::<DtyFrameIndex>::new(
            frame_index_var_id,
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
            "int",
            "iFrame",
            producer,
            graph_desc,
        )?;
    }

    if contains_keyword(shader_code, "iDate") {
        let producer = graph_desc.add_node(DtnVariable::<DtyDate>::new_ambient(VariableId(
            "/Exposed/date".to_owned(),
        )));
        add_builtin_uniform(
            code_builder,
            uniforms,
            "vec4",
            "iDate",
            producer,
            graph_desc,
        )?;
    }
    if contains_keyword(shader_code, "iMouse") {
        let producer = graph_desc.add_node(DtnConstant::new(Vec4Value::new(0., 0., 0., 0.)));
        add_builtin_uniform(
            code_builder,
            uniforms,
            "vec4",
            "iMouse",
            producer,
            graph_desc,
        )?;
    }

    // if contains_keyword(shader_code, "iResolution")
    {
        // Always add iResolution because we need it to flip Y // TODO(Shadertoy) Is this still true ?
        // The `vec2` field type drives an `ImageSize -> Vec2` convert at wiring.
        let render_size = graph_desc.add_node(DtnRenderSize);
        add_builtin_uniform(
            code_builder,
            uniforms,
            "vec2", // TODO should be a vec3, with z as the pixel aspect ratio (usually 1)
            "iResolution",
            render_size,
            graph_desc,
        )?;
    }
    Ok(())
}

/// Declares the UBO field (in the shader source) and records the producer that
/// feeds it. `glsl_type` is the field's declared representation type; a producer
/// of a different type gets an explicit `DtnConvertTo` inserted here (e.g. a
/// `FrameIndex` feeding an `int`).
fn add_builtin_uniform(
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut UniformProducers,
    glsl_type: &str,
    isf_name: &str,
    producer: impl IntoOutputPin,
    graph: &mut IrGraph,
) -> Result<()> {
    code_builder.add_ubo_fields(&format!("{glsl_type} {isf_name};\n"));
    let producer = convert_to_if_needed(graph, producer, data_type_of_glsl_type(glsl_type)?)?;
    uniforms.push((isf_name.to_owned(), producer));
    Ok(())
}

#[derive(Default)]
// TODO this struct is currently duplicated with ISF
pub(super) struct ShaderCodeBuilder {
    ubo_fields: String,
    /// Declarations for types whose GLSL type differs from UBO representation
    /// (e.g. bool stored as uint). See `40-Bool Input Global Variable.md`.
    pub(super) ubo_type_conversions: String,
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
        let ubo_type_conversions = &self.ubo_type_conversions;
        let shared_preamble = format!(
            r"
{ubo_declaration}
{ubo_type_conversions}
"
        );

        // HACK(Shadertoy) Redefine gl_FragCoord to flip Y so it matches the OpenGL convention that ISF shaders expect
        let fragment = format!(
            "\
out vec4 _coollab_OutColor;
#define gl_FragCoord vec4(gl_FragCoord.x, iResolution.y - gl_FragCoord.y, gl_FragCoord.zw) // TODO(Shadertoy) TODO(ISF) Do we really need this hack ? Can't we just flip the image afterwards or something?
{shared_preamble}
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

fn create_ubo_node(
    isf_name: &str,
    uniforms: UniformProducers,
    fragment_module: &naga::Module,
    graph: &mut IrGraph,
) -> Result<OutputPin<DtyUniformBuffer>> {
    let layout = reflect_ubo_layout(fragment_module, UBO_NAME)?;
    let mut ubo = DtnUniformBuffer::new(layout);
    ubo.label = Some(format!("Uniforms ({isf_name})"));
    ubo.connect_uniforms(uniforms)?;
    Ok(graph.add_node(ubo))
}

pub(super) fn create_render_pass_node(
    isf_name: &str,
    fragment_module: &naga::Module,
    ubo: OutputPin<DtyUniformBuffer>,
    graph: &mut IrGraph,
) -> Result<OutputPin<DtyImage>> {
    // Create the shader node
    let label = format!("'{isf_name}'");

    let vertex_shader = graph.add_node(DtnShaderModule::wgsl(VERTEX_WGSL, ShaderStage::Vertex));
    let fragment_shader = graph.add_node(DtnShaderModule::wgsl(
        naga_module_to_wgsl(fragment_module)?,
        ShaderStage::Fragment,
    ));
    let vertex_module = VERTEX_MODULE.as_ref().map_err(String::clone)?;
    let reflected_layouts = reflect_bind_group_layouts(&[
        (vertex_module, wgpu::ShaderStages::VERTEX),
        (fragment_module, wgpu::ShaderStages::FRAGMENT),
    ])?;
    let mut layouts = BindGroupLayouts::add_to_graph(graph, reflected_layouts, &label);
    let (group_index, bind_group) = layouts.build_bind_group(
        graph,
        BIND_GROUP_INDEX,
        Some(format!("{label} bind group")),
        vec![(UBO_NAME.to_owned(), ubo.into_output_pin())],
    )?;
    layouts.verify_all_bind_groups_created()?;
    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.label = Some(format!("{label} pipeline"));
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.vertex_shader.connect(vertex_shader);
        pipeline.fragment_shader.connect(fragment_shader);
        layouts.connect_to_render_pipeline(&mut pipeline);
        graph.add_node(pipeline)
    };

    let render_size = graph.add_node(DtnRenderSize);

    let color_attachment = {
        let mut color_attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        color_attachment.size.connect(render_size);
        color_attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.0, 0.0, 0.0, 0.0))));
        graph.add_node(color_attachment)?
    };

    let render_pass = {
        let mut render_pass = DtnRenderPass::new();
        render_pass.label = Some(label);
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        // Bufferless fullscreen triangle.
        render_pass
            .vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(3))));
        render_pass.add_bind_group(group_index, bind_group);
        render_pass.add_color_attachment("color", color_attachment);
        graph.add_node(render_pass)
    };
    render_pass
        .output_pin_named("color")?
        .try_typed::<DtyImage>()
}

impl TypedDataNode for DtnShadertoy {
    type Outputs = Result<OutputPin<DtyImage>>;
    /// Appends the shader's whole pass (UBO, pipeline, render pass) into
    /// `graph`, returning the rendered image.
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        // Parse each stage once and apply the foreign-GLSL fixes + ISF v1->v2 aliases. The
        // image-dependent passes (image-call expansion, sampler aliasing) run later in
        // `ShaderCodeBuilder::build`, once the image names are known.
        let fragment_tu =
            parse_and_adapt_shadertoy_glsl(&self.shader_code, naga::ShaderStage::Fragment)?;

        let isf_name = "some_shadertoy"; // TODO

        let fragment_code = ast::emit(&fragment_tu);

        let ShaderCodeBuildOutput {
            code_builder,
            uniforms,
        } = build_shader_code(
            &fragment_code, // TODO can receive the ast, don't re-convert to glsl code
            graph,
            isf_name,
        )?;

        let shader_code = code_builder.build(&fragment_code)?;

        let fragment_module = glsl_to_naga_module(
            &shader_code,
            naga::ShaderStage::Fragment,
            Default::default(),
        )?;
        let ubo = create_ubo_node(isf_name, uniforms, &fragment_module, graph)?;

        // TODO(ISF) debug option to print the graph and surface the output

        create_render_pass_node(isf_name, &fragment_module, ubo, graph)
    }
}
