use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::{initial_color_attachment, initial_depth_stencil_attachment};
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

/// Tests that disabling depth writes (`depth_write_enabled: Some(false)`) prevents updating the depth buffer.
/// Pass 1 (Opaque): Draws Cyan triangle at Z=0.5 (depth write ON). Depth buffer = 0.5.
/// Pass 2 (Read-only depth): Draws Magenta triangle at Z=0.0 (depth write OFF). Renders Magenta, depth stays 0.5.
/// Pass 3 (Opaque): Draws Yellow triangle at Z=0.3 (depth write ON). Tested against depth buffer (0.3 < 0.5 -> PASSES).
/// If Pass 2 had written depth 0.0, Pass 3 would fail (0.3 is not < 0.0) and be hidden.
pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::new();

    // Pass 1: Opaque Cyan triangle at Z=0.5
    #[rustfmt::skip]
    let vertices_1 = vec![
        -0.6f32,  0.6, 0.5,   0.0, 1.0, 1.0, 1.0,
        -0.6,    -0.6, 0.5,   0.0, 1.0, 1.0, 1.0,
         0.6,    -0.6, 0.5,   0.0, 1.0, 1.0, 1.0,
    ];
    let indices_1 = vec![0, 1, 2];

    // Pass 2: Transparent Magenta triangle at Z=0.0 (depth write OFF)
    #[rustfmt::skip]
    let vertices_2 = vec![
        -0.4f32,  0.4, 0.0,   1.0, 0.0, 1.0, 1.0,
        -0.4,    -0.4, 0.0,   1.0, 0.0, 1.0, 1.0,
         0.4,    -0.4, 0.0,   1.0, 0.0, 1.0, 1.0,
    ];
    let indices_2 = vec![0, 1, 2];

    // Pass 3: Opaque Yellow triangle at Z=0.3 (depth write ON)
    #[rustfmt::skip]
    let vertices_3 = vec![
        -0.2f32,  0.2, 0.3,   1.0, 1.0, 0.0, 1.0,
        -0.2,    -0.2, 0.3,   1.0, 1.0, 0.0, 1.0,
         0.2,    -0.2, 0.3,   1.0, 1.0, 0.0, 1.0,
    ];
    let indices_3 = vec![0, 1, 2];

    let v_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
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

    let v_buffer_1 = graph.add_node(IrnVertexBuffer::new(vertices_1));
    let i_buffer_1 = graph.add_node(IrnIndexBuffer::new(indices_1));

    let v_buffer_2 = graph.add_node(IrnVertexBuffer::new(vertices_2));
    let i_buffer_2 = graph.add_node(IrnIndexBuffer::new(indices_2));

    let v_buffer_3 = graph.add_node(IrnVertexBuffer::new(vertices_3));
    let i_buffer_3 = graph.add_node(IrnIndexBuffer::new(indices_3));

    let vertex = graph.add_node(IrnShaderModule::wgsl(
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

    let fragment = graph.add_node(IrnShaderModule::wgsl(
        r#"
@fragment
fn main(@location(0) color: vec4f) -> @location(0) vec4f {
    return color;
}
        "#,
        ShaderStage::Fragment,
    ));

    // Pipeline Opaque (Depth Write ON)
    let pipeline_opaque_node = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        }];
        pipeline.depth_stencil_state = Some(default_depth_stencil_state(
            wgpu::TextureFormat::Depth32Float,
        ));
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        pipeline.add_vertex_buffer_layout(v_buffer_layout);
        graph.add_node(pipeline)
    };

    // Pipeline Read-Only Depth (Depth Write OFF)
    let pipeline_read_only_depth_node = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.color_targets = vec![wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        }];
        pipeline.depth_stencil_state = Some(wgpu::DepthStencilState {
            depth_write_enabled: Some(false),
            ..default_depth_stencil_state(wgpu::TextureFormat::Depth32Float)
        });
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        pipeline.add_vertex_buffer_layout(v_buffer_layout);
        graph.add_node(pipeline)
    };

    let render_size = graph.add_node(IrnRenderSize);

    // Initial attachments for Pass 1 (Clears depth to 1.0, color to dark grey)
    let depth_attachment_1 = initial_depth_stencil_attachment(
        &mut graph,
        render_size,
        wgpu::TextureFormat::Depth32Float,
    );
    let color_attachment_1 = initial_color_attachment(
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

    // Pass 1: Opaque Cyan (Depth Write ON)
    let pass_1_node = {
        let mut pass = IrnRenderPass::new();
        pass.label = Some("Opaque Pass 1".into());
        pass.pipeline.connect(pipeline_opaque_node);
        pass.render_size.connect(render_size);
        pass.set_depth_stencil_attachment(depth_attachment_1);
        pass.add_color_attachment("color", color_attachment_1);
        pass.add_vertex_buffer(v_buffer_1);
        pass.set_index_buffer(i_buffer_1);
        pass.vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(3))));
        graph.add_node(pass)
    };

    // Attachments for Pass 2 (Loads color & depth from Pass 1)
    let mut depth_attachment_2 = IrnDepthStencilAttachment::new();
    depth_attachment_2
        .input_pins
        .depth
        .connect(pass_1_node.output_pin_named("depth")?)?;
    let depth_attachment_2_node = graph.add_node(depth_attachment_2);

    let mut color_attachment_2 = IrnColorAttachment::new();
    color_attachment_2
        .input_pins
        .image
        .connect(pass_1_node.output_pin_named("color")?)?;
    let color_attachment_2_node = graph.add_node(color_attachment_2);

    // Pass 2: Transparent Magenta at Z=0.0 (Depth Write OFF)
    let pass_2_node = {
        let mut pass = IrnRenderPass::new();
        pass.label = Some("Read-Only Depth Pass 2".into());
        pass.pipeline.connect(pipeline_read_only_depth_node);
        pass.render_size.connect(render_size);
        pass.set_depth_stencil_attachment(depth_attachment_2_node);
        pass.add_color_attachment("color", color_attachment_2_node);
        pass.add_vertex_buffer(v_buffer_2);
        pass.set_index_buffer(i_buffer_2);
        pass.vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(3))));
        graph.add_node(pass)
    };

    // Attachments for Pass 3 (Loads color & depth from Pass 2)
    let mut depth_attachment_3 = IrnDepthStencilAttachment::new();
    depth_attachment_3
        .input_pins
        .depth
        .connect(pass_2_node.output_pin_named("depth")?)?;
    let depth_attachment_3_node = graph.add_node(depth_attachment_3);

    let mut color_attachment_3 = IrnColorAttachment::new();
    color_attachment_3
        .input_pins
        .image
        .connect(pass_2_node.output_pin_named("color")?)?;
    let color_attachment_3_node = graph.add_node(color_attachment_3);

    // Pass 3: Opaque Yellow at Z=0.3 (Depth Write ON)
    let pass_3_node = {
        let mut pass = IrnRenderPass::new();
        pass.label = Some("Opaque Pass 3".into());
        pass.pipeline.connect(pipeline_opaque_node);
        pass.render_size.connect(render_size);
        pass.set_depth_stencil_attachment(depth_attachment_3_node);
        pass.add_color_attachment("color", color_attachment_3_node);
        pass.add_vertex_buffer(v_buffer_3);
        pass.set_index_buffer(i_buffer_3);
        pass.vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(3))));
        graph.add_node(pass)
    };

    let output = pass_3_node.output_pin_named("color")?;
    graph.set_output(output);

    Ok(Ir::from_node(graph))
}
