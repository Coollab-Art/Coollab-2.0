use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::initial_color_attachment;
use runtime::operations::{
    prelude::{DtyUint, ShaderStage},
    wgpu,
};
use values::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::new();
    let mut ctx = IrConstructionCtx::default();

    let start_id = VariableId("instance_start".to_owned());
    ctx.register_variable(
        start_id.clone(),
        NamedVariable {
            name: "instance_start".to_owned(),
            value: ValueWithMetadata::Uint(UintValue(0), UintMetadata::default()),
        },
    );
    let end_id = VariableId("instance_end".to_owned());
    ctx.register_variable(
        end_id.clone(),
        NamedVariable {
            name: "instance_end".to_owned(),
            value: ValueWithMetadata::Uint(UintValue(3), UintMetadata::default()),
        },
    );

    let vertices = vec![
        0.0f32, 0.2, 0.0, // top
        -0.2, -0.2, 0.0, // bottom left
        0.2, -0.2, 0.0, // bottom right
    ];

    let instances = vec![
        -0.5f32, 0.0, 0.0, // instance 0: left
        0.0, 0.0, 0.0, // instance 1: center
        0.5, 0.0, 0.0, // instance 2: right
    ];

    let layout_pos = graph.add_node(IrnVertexBufferLayout::new(
        3 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }],
    ));
    let buf_pos = graph.add_node(IrnVertexBuffer::new(vertices));

    let layout_inst = graph.add_node(IrnVertexBufferLayout::new(
        3 * 4,
        wgpu::VertexStepMode::Instance,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 1,
        }],
    ));
    let buf_inst = graph.add_node(IrnVertexBuffer::new(instances));

    let vertex = graph.add_node(IrnShaderModule::wgsl(
        r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
};

@vertex
fn main(
    @location(0) position: vec3f,
    @location(1) offset: vec3f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position + offset, 1.0);
    return out;
}
        "#,
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(IrnShaderModule::wgsl(
        r#"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 0.0, 1.0, 1.0);
}
        "#,
        ShaderStage::Fragment,
    ));

    let mut pipeline =
        IrnRenderPipeline::new(vec![wgpu::TextureFormat::Rgba8Unorm.into()], None, vec![]);
    pipeline.vertex_shader.connect(vertex);
    pipeline.fragment_shader.connect(fragment);
    pipeline.add_vertex_buffer_layout(layout_pos);
    pipeline.add_vertex_buffer_layout(layout_inst);
    let pipeline_node = graph.add_node(pipeline);

    let render_size = graph.add_node(IrnRenderSize);

    let color_attachment_node = initial_color_attachment(
        &mut graph,
        render_size,
        wgpu::TextureFormat::Rgba8Unorm,
        ColorValue {
            r: 0.1,
            g: 0.1,
            b: 0.1,
            a: 1.0,
        },
    );

    let mut render_pass = IrnRenderPass::new(None, vec![], 3);
    render_pass.pipeline.connect(pipeline_node);
    render_pass.render_size.connect(render_size);
    render_pass.add_color_attachment("color", color_attachment_node);
    render_pass.add_vertex_buffer(buf_pos);
    render_pass.add_vertex_buffer(buf_inst);
    render_pass.set_instance_start(graph.add_node(IrnVariable::<DtyUint>::new(start_id)));
    render_pass.set_instance_end(graph.add_node(IrnVariable::<DtyUint>::new(end_id)));

    let output = graph.add_node(render_pass).output_pin_named("color")?;
    graph.set_output(output);

    Ok(ctx.finish(graph))
}
