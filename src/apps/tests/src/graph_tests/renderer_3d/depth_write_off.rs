use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::{
    DtnInitialColorAttachment, DtnInitialDepthStencilAttachment, DtnSideBySide, DtnSquareRenderSize,
};
use compiler::ir::*;
use compiler::pin::*;
use runtime::operations::{
    prelude::{DtyImageSize, ShaderStage},
    wgpu,
};
use values::prelude::*;

/// Tests that disabling depth writes (`depth_write_enabled: Some(false)`) prevents updating the depth buffer.
/// Pass 1 (Read-only depth): Draws Magenta triangle at Z=0.0 (depth write OFF). Depth stays 1.0 (cleared value).
/// Pass 2 (Opaque): Draws Cyan triangle at Z=0.5 (depth write ON). Tested against depth buffer (0.5 < 1.0 -> PASSES).
/// If Pass 1 had written depth 0.0, Pass 2 would fail (0.5 is not < 0.0) and be hidden.
pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let render_size = graph.add_node(DtnSquareRenderSize::new()); // Square size so the two situations fit side-by-side undistorted

    // First situation: depth_write_off (Magenta depth write OFF, Cyan depth write ON)
    let mut current_pass_1: Option<OutputPins> = None;
    add_triangle_to_graph(
        &mut graph,
        render_size,
        &mut current_pass_1,
        [1.0, 0.0, 1.0], // color
        [0.0, 0.0, 0.0], // position offset
        false,           // enable depth writing
    )?;
    let final_pass_1 = add_triangle_to_graph(
        &mut graph,
        render_size,
        &mut current_pass_1,
        [0.0, 1.0, 1.0], // color
        [0.2, 0.2, 0.5], // position offset
        true,            // enable depth writing
    )?;

    // Second situation: depth_write_on (Magenta depth write ON, Cyan depth write ON)
    let mut current_pass_2: Option<OutputPins> = None;
    add_triangle_to_graph(
        &mut graph,
        render_size,
        &mut current_pass_2,
        [1.0, 0.0, 1.0], // color
        [0.0, 0.0, 0.0], // position offset
        true,            // enable depth writing
    )?;
    let final_pass_2 = add_triangle_to_graph(
        &mut graph,
        render_size,
        &mut current_pass_2,
        [0.0, 1.0, 1.0], // color
        [0.2, 0.2, 0.5], // position offset
        true,            // enable depth writing
    )?;

    let side_by_side = {
        let mut side_by_side = DtnSideBySide::new();
        side_by_side.add_image(final_pass_1.output_pin_named("color")?)?;
        side_by_side.add_image(final_pass_2.output_pin_named("color")?)?;
        graph.add_node(side_by_side)
    };
    graph.set_output(side_by_side);

    Ok(Box::new(graph))
}

fn add_triangle_to_graph(
    graph: &mut DataGraph,
    render_size: OutputPin<DtyImageSize>,
    current_pass: &mut Option<OutputPins>,
    color: [f32; 3],
    position_offset: [f32; 3],
    enable_depth_write: bool,
) -> Result<OutputPins> {
    let vertex_buffer_layout = graph.add_node(DtnVertexBufferLayout::new(
        7 * 4,
        wgpu::VertexStepMode::Vertex,
        vec![
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 12,
                shader_location: 1,
            },
        ],
    ));

    let vertex_shader_module = graph.add_node(DtnShaderModule::wgsl(
        r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4f,
    @location(0) color: vec4f,
};
@vertex
fn main(
    @location(0) position: vec3f,
    @location(1) color: vec4f,
) -> VertexOutput {
    var out: VertexOutput;
    out.clip_position = vec4f(position, 1.0);
    out.color = color;
    return out;
}
        "#,
        ShaderStage::Vertex,
    ));

    let fragment_shader_module = graph.add_node(DtnShaderModule::wgsl(
        r#"
@fragment
fn main(@location(0) color: vec4f) -> @location(0) vec4f {
    return color;
}
        "#,
        ShaderStage::Fragment,
    ));

    let pipeline_node = {
        let mut pipeline = DtnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: if enable_depth_write {
                None
            } else {
                Some(wgpu::BlendState::ALPHA_BLENDING)
            },
            write_mask: wgpu::ColorWrites::ALL,
        }];
        pipeline.depth_stencil_state = Some(wgpu::DepthStencilState {
            depth_write_enabled: Some(enable_depth_write),
            ..default_depth_stencil_state(wgpu::TextureFormat::Depth32Float)
        });
        pipeline.vertex_shader.connect(vertex_shader_module);
        pipeline.fragment_shader.connect(fragment_shader_module);
        pipeline.add_vertex_buffer_layout(vertex_buffer_layout);
        graph.add_node(pipeline)
    };

    let vertices = vec![
        -0.5f32 + position_offset[0],
        0.5 + position_offset[1],
        position_offset[2],
        color[0],
        color[1],
        color[2],
        1.0,
        -0.5 + position_offset[0],
        -0.5 + position_offset[1],
        position_offset[2],
        color[0],
        color[1],
        color[2],
        1.0,
        0.5 + position_offset[0],
        -0.5 + position_offset[1],
        position_offset[2],
        color[0],
        color[1],
        color[2],
        1.0,
    ];
    let indices = vec![0, 1, 2];

    let vertex_buffer = {
        let mut vertex_buffer = DtnVertexBuffer::new();
        vertex_buffer.data = vertices;
        graph.add_node(vertex_buffer)
    };
    let index_buffer = {
        let mut index_buffer = DtnIndexBuffer::new();
        index_buffer.data = indices;
        graph.add_node(index_buffer)
    };

    let depth_attachment = if let Some(prev) = current_pass {
        let mut attachment = DtnDepthStencilAttachment::new();
        attachment.depth.connect(prev.output_pin_named("depth")?)?;
        graph.add_node(attachment)
    } else {
        let mut attachment =
            DtnInitialDepthStencilAttachment::new(wgpu::TextureFormat::Depth32Float);
        attachment.size.connect(render_size);
        graph.add_node(attachment)
    };

    let color_attachment = if let Some(prev) = current_pass {
        let mut attachment = DtnColorAttachment::new();
        attachment.image.connect(prev.output_pin_named("color")?)?;
        graph.add_node(attachment)
    } else {
        let mut attachment = DtnInitialColorAttachment::new(wgpu::TextureFormat::Rgba8Unorm);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(0.1, 0.1, 0.1, 1.0))));
        graph.add_node(attachment)
    };

    let pass_node = {
        let mut pass = DtnRenderPass::new();
        pass.label = Some(if enable_depth_write {
            "Opaque Pass".into()
        } else {
            "Read-Only Depth Pass".into()
        });
        pass.pipeline.connect(pipeline_node);
        pass.render_size.connect(render_size);
        pass.set_depth_stencil_attachment(depth_attachment);
        pass.add_color_attachment("color", color_attachment);
        pass.add_vertex_buffer(vertex_buffer);
        pass.set_index_buffer(index_buffer);
        pass.vertex_end
            .connect(graph.add_node(DtnConstant::new(UintValue(3))));
        graph.add_node(pass)
    };

    *current_pass = Some(pass_node.clone());
    Ok(pass_node)
}
