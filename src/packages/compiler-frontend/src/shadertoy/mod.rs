use compiler_backend::{
    ir::{
        ErasedValuePin, InputPinView, IrBindGroup, IrBindGroupEntry, IrGraph, IrnConstant,
        IrnConvert, IrnMakeRenderPipeline, IrnMakeShader, IrnRenderPass, IrnRenderSize, IrnTime,
        IrnUniformBuffer,
    },
    system_variables::add_system_variables,
};
use runtime::operations::{
    prelude::{
        DataType, IrPinRef, OutputPin, OutputTargetDesc, ShaderLanguage, ShaderStage, TimeField,
        dtype,
    },
    wgpu,
};
use utils::{Error, Result, contains_keyword, format_base36, stable_hash_two_strings};
use values::{
    EnumValueBridge, prelude::{
        EnumValue, FrameIndexMetadata, FrameIndexValue, StringValue, TimeMetadata, TimeValue, ValueWithMetadata, Vec4Value,
    },
};
use variables::prelude::{NamedVariable, VariableId};

use crate::{
    compiled_module::CompiledModule,
    glsl::{
        ForeignGlslFixes, VaryingRewrite, apply_foreign_glsl_fixes, ast, glsl_to_naga_module,
        naga_module_to_wgsl,
    },
};

pub fn compile(shader_code: &str) -> Result<IrGraph> {
    let mut graph = IrGraph::default();

    // Parse each stage once and apply the foreign-GLSL fixes + ISF v1->v2 aliases. The
    // image-dependent passes (image-call expansion, sampler aliasing) run later in
    // `ShaderCodeBuilder::build`, once the image names are known.
    let fragment_tu = parse_and_adapt_shadertoy_glsl(shader_code, naga::ShaderStage::Fragment)?;

    add_system_variables(&mut graph);

    let mut isf_name = "some_shadertoy"; // TODO

    let fragment_code = ast::emit(&fragment_tu);

    let ShaderCodeBuildOutput {
        code_builder,
        mut uniforms,
    } = build_shader_code(
        &fragment_code, // TODO can receive the ast, don't re-convert to glsl code
        &mut graph,
        isf_name,
    )?;

    let shader_code = code_builder.build(&fragment_code)?;

    let ubo_node = create_ubo_node(isf_name, &mut uniforms, &mut graph);

    let output_node = create_render_pass_node(isf_name, &shader_code, &ubo_node, &mut graph)?;

    graph.set_output(output_node);

    // TODO(ISF) debug option to print the graph and surface the output

    Ok(graph)

    // Ok(CompiledModule {
    //     graph,
    //     ModuleSignature::Generator,
    //     &[],
    //     label: base_name.to_owned(),
    // })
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
    uniforms: Vec<ErasedValuePin>,
}

fn build_shader_code(
    combined_code: &str,
    graph_desc: &mut IrGraph,
    isf_name: &str,
) -> Result<ShaderCodeBuildOutput> {
    let mut code_builder = ShaderCodeBuilder::default();
    let mut uniforms = Vec::<ErasedValuePin>::new();

    add_builtin_shadertoy_uniforms(
        combined_code,
        isf_name,
        &mut code_builder,
        &mut uniforms,
        graph_desc,
    );

    Ok(ShaderCodeBuildOutput {
        code_builder,
        uniforms,
    })
}

pub(super) fn add_builtin_shadertoy_uniforms(
    shader_code: &str,
    isf_name: &str,
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut Vec<ErasedValuePin>,
    graph_desc: &mut IrGraph,
) {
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
        let time_var_id = VariableId(format!(
            "Time@{}",
            format_base36(stable_hash_two_strings(isf_name, "TIME"))
        ));
        graph_desc.add_variable(
            time_var_id.clone(),
            NamedVariable {
                name: "Time".to_owned(),
                value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
            },
        );
        if uses_time {
            let producer = graph_desc
                .add_node(IrnTime::new(time_var_id.clone(), TimeField::Time))
                .into();
            add_builtin_uniform(
                code_builder,
                uniforms,
                "float",
                "iTime",
                DataType::Float,
                producer,
            );
        }
        if uses_timedelta {
            let producer = graph_desc
                .add_node(IrnTime::new(time_var_id.clone(), TimeField::DeltaTime)) // TODO should have two nodes IrnTime and IrnDeltaTime, not a single one with a TimeField
                .into();
            add_builtin_uniform(
                code_builder,
                uniforms,
                "float",
                "iTimeDelta",
                DataType::Float,
                producer,
            );
        }
        if uses_framerate {
            let producer = graph_desc
                .add_node(IrnTime::new(time_var_id, TimeField::FrameRate)) // TODO should have two nodes IrnTime and IrnDeltaTime, not a single one with a TimeField
                .into();
            add_builtin_uniform(
                code_builder,
                uniforms,
                "float",
                "iFrameRate",
                DataType::Float,
                producer,
            );
        }
    }

    if contains_keyword(shader_code, "iFrame") {
        let frame_index_var_id = VariableId(format!(
            "FrameIndex@{}",
            format_base36(stable_hash_two_strings(isf_name, "FRAMEINDEX"))
        ));
        graph_desc.add_variable(
            frame_index_var_id.clone(),
            NamedVariable {
                name: "Frame Index".to_owned(),
                value: ValueWithMetadata::FrameIndex(
                    FrameIndexValue::ZERO,
                    FrameIndexMetadata::default(),
                ),
            },
        );
        let producer = graph_desc.add_variable_node(frame_index_var_id, DataType::FrameIndex);
        add_builtin_uniform(
            code_builder,
            uniforms,
            "int",
            "iFrame",
            DataType::FrameIndex,
            producer,
        );
    }

    if contains_keyword(shader_code, "iDate") {
        let producer =
            graph_desc.add_variable_node(VariableId("/Exposed/date".to_owned()), DataType::Date);
        add_builtin_uniform(
            code_builder,
            uniforms,
            "vec4",
            "iDate",
            DataType::Date,
            producer,
        );
    }
    if contains_keyword(shader_code, "iMouse") {
        let producer =
            graph_desc.add_node(IrnConstant{
                value : Vec4Value::new(0., 0., 0., 0.)
            });
        add_builtin_uniform(
            code_builder,
            uniforms,
            "vec4",
            "iMouse",
            DataType::Vec4,
            producer.into(),
        );
    }

    // if contains_keyword(shader_code, "iResolution")
    {
        // Always add iResolution because we need it to flip Y // TODO(Shadertoy) Is this still true ?
        let render_size = graph_desc.add_node(IrnRenderSize);
        let mut render_size_as_vec2 = IrnConvert::<dtype::ImageSize, dtype::Vec2>::new();
        render_size_as_vec2.input.connect(render_size);
        let render_size_as_vec2 = graph_desc.add_node(render_size_as_vec2);
        add_builtin_uniform(
            code_builder,
            uniforms,
            "vec2", // TODO should be a vec3, with z as the pixel aspect ratio (usually 1)
            "iResolution",
            DataType::ImageSize,
            render_size_as_vec2.into(),
        );
    }
}

fn add_builtin_uniform(
    code_builder: &mut ShaderCodeBuilder,
    uniforms: &mut Vec<ErasedValuePin>,
    glsl_type: &str,
    isf_name: &str,
    data_type: DataType,
    producer: IrPinRef,
) {
    code_builder.add_ubo_fields(&format!("{glsl_type} {isf_name};\n"));
    let mut pin = ErasedValuePin::new(isf_name, data_type);
    pin.set_from(Some(producer));
    uniforms.push(pin);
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
layout (set = 0, binding = 0) uniform _coollab_UniformBufferObject {{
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
    uniforms: &mut Vec<ErasedValuePin>,
    graph: &mut IrGraph,
) -> IrPinRef {
    graph
        .add_node(IrnUniformBuffer {
            label: Some(format!("Uniforms ({isf_name})")),
            uniforms: std::mem::take(uniforms),
        })
        .into()
}

pub(super) fn create_render_pass_node(
    isf_name: &str,
    fragment_code: &str,
    ubo_node: &IrPinRef,
    graph: &mut IrGraph,
) -> Result<IrPinRef> {
    // Create the shader node
    let label = format!("'{isf_name}'");
    let bind_groups = vec![IrBindGroup {
        entries: vec![IrBindGroupEntry::uniform_buffer(*ubo_node)],
    }];

    // TODO(ISF) switch the shader code from WGSL to ShaderSource::Naga (or keep
    // GLSL) once our naga fork is bumped to match wgpu's naga version, so we
    // don't force a naga dependency on other runtimes and avoid the WGSL roundtrip.
    let vertex_shader = make_wgsl_shader_node(
        graph,
        include_str!("./vertex.wgsl").into(),
        ShaderStage::Vertex,
    );
    let fragment_shader = make_wgsl_shader_node(
        graph,
        naga_module_to_wgsl(&glsl_to_naga_module(
            fragment_code,
            naga::ShaderStage::Fragment,
            Default::default(),
        )?)?,
        ShaderStage::Fragment,
    );
    let bind_group_layouts = bind_groups.iter().map(IrBindGroup::layout).collect();
    let mut pipeline =
        IrnMakeRenderPipeline::new(wgpu::TextureFormat::Rgba8Unorm, bind_group_layouts);
    pipeline.label = Some(format!("{label} pipeline"));
    pipeline.vertex_shader.connect(vertex_shader);
    pipeline.fragment_shader.connect(fragment_shader);
    let pipeline_node = graph.add_node(pipeline);

    let mut render_pass = IrnRenderPass::new(
        Some(label),
        bind_groups,
        OutputTargetDesc::TransientTexture,
        3,
    );
    render_pass.pipeline.connect(pipeline_node);
    render_pass
        .render_size
        .connect(graph.add_node(IrnRenderSize)); // TODO(Shadertoy) reuse the other IrnRenderSize
    let output_node: IrPinRef = graph.add_node(render_pass).into();

    Ok(output_node)
}

fn make_wgsl_shader_node(
    // TODO this function should move to a helper file, its generic
    // TODO this function is duplicated with ISF
    graph: &mut IrGraph,
    wgsl: String,
    stage: ShaderStage,
) -> OutputPin<dtype::Shader> {
    let code = graph.add_node(IrnConstant::new(StringValue(wgsl)));
    let language = graph.add_node(IrnConstant::new(EnumValue::label_only(
        ShaderLanguage::Wgsl.label(),
    )));
    let stage = graph.add_node(IrnConstant::new(EnumValue::label_only(stage.label()))); // TODO use the auto bridge for enums
    let entry_point = graph.add_node(IrnConstant::new(StringValue("main".to_owned())));
    let mut shader = IrnMakeShader::new();
    shader.code.connect(code);
    shader.language.connect(language);
    shader.stage.connect(stage);
    shader.entry_point.connect(entry_point);
    graph.add_node(shader)
}
