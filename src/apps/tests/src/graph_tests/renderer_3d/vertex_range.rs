use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::DtnInitialColorAttachment;
use runtime::operations::{
    prelude::{DtyUint, ShaderStage},
    wgpu,
};
use values::prelude::*;
use variables::prelude::*;

/// Draws a sub-range of a vertex buffer holding three triangles, via the
/// `vertex_start`/`vertex_end` pins (partial-mesh draws; see
/// `130-Node Construction API.md`).
pub fn test() -> Result<Ir> {
    let mut graph = IrGraph::new();

    let start_id = VariableId("vertex_start".to_owned());
    graph.ctx_mut().register_variable(
        start_id.clone(),
        NamedVariable {
            name: "vertex_start".to_owned(),
            value: ValueWithMetadata::Uint(UintValue(0), UintMetadata::default()),
        },
    );
    let end_id = VariableId("vertex_end".to_owned());
    graph.ctx_mut().register_variable(
        end_id.clone(),
        NamedVariable {
            name: "vertex_end".to_owned(),
            value: ValueWithMetadata::Uint(UintValue(9), UintMetadata::default()),
        },
    );

    // Three triangles: left, center, right.
    let mut vertices = Vec::new();
    for x in [-0.5f32, 0.0, 0.5] {
        vertices.extend([
            // top
            x,
            0.2,
            // bottom left
            x - 0.2,
            -0.2,
            // bottom right
            x + 0.2,
            -0.2,
        ]);
    }

    let vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
        2 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 0,
        }],
    ));
    let vertex_buffer = {
        let mut vertex_buffer = DtnVertexBuffer::new();
        vertex_buffer.data = vertices;
        graph.add_node(vertex_buffer)
    };

    let vertex_shader = graph.add_node(DtnShaderModule::wgsl(
        r"
@vertex
fn main(@location(0) position: vec2f) -> @builtin(position) vec4f {
    return vec4f(position, 0.0, 1.0);
}
        ",
        ShaderStage::Vertex,
    ));
    let fragment_shader = graph.add_node(DtnShaderModule::wgsl(
        r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0, 0.0, 1.0, 1.0);
}
        ",
        ShaderStage::Fragment,
    ));

    let pipeline = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        pipeline.vertex_shader.connect(vertex_shader);
        pipeline.fragment_shader.connect(fragment_shader);
        pipeline.add_vertex_buffer_layout(vertex_buffer_layout);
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
        render_pass.add_vertex_buffer(vertex_buffer);
        render_pass.set_vertex_start(graph.add_node(DtnVariable::<DtyUint>::new(start_id)));
        render_pass
            .vertex_end
            .connect(graph.add_node(DtnVariable::<DtyUint>::new(end_id)));
        graph.add_node(render_pass)
    };

    graph.set_output(render_pass.output_pin_named("color")?);

    Ok(Ir::from_graph(graph))
}
