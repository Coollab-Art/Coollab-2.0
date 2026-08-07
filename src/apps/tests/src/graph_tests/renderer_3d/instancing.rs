use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::DtnInitialColorAttachment;
use runtime::operations::{
    prelude::{DtyUint, ShaderStage},
    wgpu,
};
use values::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Ir> {
    let mut graph = IrGraph::new();

    let start_id = VariableId("instance_start".to_owned());
    graph.ctx_mut().register_variable(
        start_id.clone(),
        NamedVariable {
            name: "instance_start".to_owned(),
            value: ValueWithMetadata::Uint(UintValue(0), UintMetadata::default()),
        },
    );
    let end_id = VariableId("instance_end".to_owned());
    graph.ctx_mut().register_variable(
        end_id.clone(),
        NamedVariable {
            name: "instance_end".to_owned(),
            value: ValueWithMetadata::Uint(UintValue(3), UintMetadata::default()),
        },
    );

    let vertices = vec![
        0.0f32, 0.2, // top
        -0.2, -0.2, // bottom left
        0.2, -0.2, // bottom right
    ];

    let instances = vec![
        -0.5f32, 0.0, // instance 0: left
        0.0, 0.0, // instance 1: center
        0.5, 0.0, // instance 2: right
    ];

    let position_vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
        2 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 0,
        }],
    ));
    let vertex_count = vertices.len() as u32 / 2; // 2 floats per vertex (X, Y); per-instance buffer does not affect this
    let position_vertex_buffer = {
        let mut vertex_buffer_pos = DtnVertexBuffer::new();
        vertex_buffer_pos.data = vertices;
        graph.add_node(vertex_buffer_pos)
    };

    let instances_vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
        2 * 4,
        wgpu::VertexStepMode::Instance,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 1,
        }],
    ));
    let instances_vertex_buffer = {
        let mut vertex_buffer_inst = DtnVertexBuffer::new();
        vertex_buffer_inst.data = instances;
        graph.add_node(vertex_buffer_inst)
    };

    let vertex = graph.add_node(DtnShaderModule::wgsl(
        r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
};

@vertex
fn main(
    @location(0) position: vec2f,
    @location(1) offset: vec2f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position + offset, 0.0, 1.0);
    return out;
}
        "#,
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(DtnShaderModule::wgsl(
        r#"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 0.0, 1.0, 1.0);
}
        "#,
        ShaderStage::Fragment,
    ));

    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        pipeline.add_vertex_buffer_layout(position_vertex_buffer_layout);
        pipeline.add_vertex_buffer_layout(instances_vertex_buffer_layout);
        graph.add_node(pipeline)
    };

    let render_size = graph.add_node(DtnRenderSize);

    let color_attachment = {
        let mut color_attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        color_attachment.size.connect(render_size);
        color_attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(color_attachment)?
    };

    let render_pass = {
        let mut render_pass = DtnRenderPass::new();
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(render_size);
        render_pass.add_color_attachment("color", color_attachment);
        render_pass.add_vertex_buffer(position_vertex_buffer);
        render_pass.add_vertex_buffer(instances_vertex_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(vertex_count))));
        render_pass.set_instance_start(graph.add_node(DtnVariable::<DtyUint>::new(start_id)));
        render_pass.set_instance_end(graph.add_node(DtnVariable::<DtyUint>::new(end_id)));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);

    Ok(Ir::from_graph(graph))
}
