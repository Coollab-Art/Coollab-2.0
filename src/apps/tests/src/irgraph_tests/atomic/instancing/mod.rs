use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::{
    prelude::{DtyUint, DtyVertexBuffer, DtyVertexBufferLayout, ShaderStage},
    wgpu,
};
use values::prelude::*;

pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();

    // Cube mesh generator
    // Each vertex is structured as: [X, Y, Z,  Nx, Ny, Nz]
    // Where (X, Y, Z) is position and (Nx, Ny, Nz) is the surface normal.
    let vertices = vec![
        // Front face (+Z) -> Normal points straight forward
        -0.5, -0.5, 0.5, 0.0, 0.0, 1.0, // 0
        0.5, -0.5, 0.5, 0.0, 0.0, 1.0, // 1
        0.5, 0.5, 0.5, 0.0, 0.0, 1.0, // 2
        -0.5, 0.5, 0.5, 0.0, 0.0, 1.0, // 3
        // Back face (-Z) -> Normal points straight backward
        0.5, -0.5, -0.5, 0.0, 0.0, -1.0, // 4
        -0.5, -0.5, -0.5, 0.0, 0.0, -1.0, // 5
        -0.5, 0.5, -0.5, 0.0, 0.0, -1.0, // 6
        0.5, 0.5, -0.5, 0.0, 0.0, -1.0, // 7
        // Right face (+X) -> Normal points straight right
        0.5, -0.5, 0.5, 1.0, 0.0, 0.0, // 8
        0.5, -0.5, -0.5, 1.0, 0.0, 0.0, // 9
        0.5, 0.5, -0.5, 1.0, 0.0, 0.0, // 10
        0.5, 0.5, 0.5, 1.0, 0.0, 0.0, // 11
        // Left face (-X) -> Normal points straight left
        -0.5, -0.5, -0.5, -1.0, 0.0, 0.0, // 12
        -0.5, -0.5, 0.5, -1.0, 0.0, 0.0, // 13
        -0.5, 0.5, 0.5, -1.0, 0.0, 0.0, // 14
        -0.5, 0.5, -0.5, -1.0, 0.0, 0.0, // 15
        // Top face (+Y) -> Normal points straight up
        -0.5, 0.5, 0.5, 0.0, 1.0, 0.0, // 16
        0.5, 0.5, 0.5, 0.0, 1.0, 0.0, // 17
        0.5, 0.5, -0.5, 0.0, 1.0, 0.0, // 18
        -0.5, 0.5, -0.5, 0.0, 1.0, 0.0, // 19
        // Bottom face (-Y) -> Normal points straight down
        -0.5, -0.5, -0.5, 0.0, -1.0, 0.0, // 20
        0.5, -0.5, -0.5, 0.0, -1.0, 0.0, // 21
        0.5, -0.5, 0.5, 0.0, -1.0, 0.0, // 22
        -0.5, -0.5, 0.5, 0.0, -1.0, 0.0, // 23
    ];

    let indices = vec![
        0, 1, 2, 2, 3, 0, // Front face
        4, 5, 6, 6, 7, 4, // Back face
        8, 9, 10, 10, 11, 8, // Right face
        12, 13, 14, 14, 15, 12, // Left face
        16, 17, 18, 18, 19, 16, // Top face
        20, 21, 22, 22, 23, 20, // Bottom face
    ];

    // Instance data: one vec3 offset per instance
    let instance_data = vec![
        -1.0, -1.0, -1.0, //
        -0.75, -0.75, -0.75, //
        -0.5, -0.5, -0.5, //
        -0.25, -0.25, -0.25, //
        0.0, 0.0, 0.0, //
        0.25, 0.25, -0.25, //
        0.5, 0.5, -0.5, //
        0.75, 0.75, -0.75, //
        1.0, 1.0, -1.0, //
    ];
    let inst_buffer = graph.add_node(IrnVertexBuffer::new(instance_data));

    let inst_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
        3 * 4, // 3 floats per instance * 4 bytes
        wgpu::VertexStepMode::Instance,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 2,
        }],
    ));

    let v_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
        6 * 4, // array_stride: 6 floats (X,Y,Z, Nx,Ny,Nz) * 4 bytes each
        wgpu::VertexStepMode::Vertex,
        vec![
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
        ],
    ));
    let v_buffer = graph.add_node(IrnVertexBuffer::new(vertices));
    let i_buffer = graph.add_node(IrnIndexBuffer::new(indices));

    let vertex = graph.add_node(IrnShaderModule::wgsl(
        include_str!("./vertex.wgsl"),
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(IrnShaderModule::wgsl(
        include_str!("./fragment.wgsl"),
        ShaderStage::Fragment,
    ));

    let mut pipeline = IrnRenderPipeline::new(
        vec![wgpu::TextureFormat::Rgba8Unorm.into()],
        Some(wgpu::TextureFormat::Depth32Float),
        vec![],
    );
    pipeline.vertex_shader.connect(vertex);
    pipeline.fragment_shader.connect(fragment);

    let mut vbl_pin = InputPin::<DtyVertexBufferLayout>::new("Layout 0");
    vbl_pin.connect(v_buffer_layout);
    pipeline.vertex_buffer_layouts.push(vbl_pin);

    let mut inst_layout_pin = InputPin::<DtyVertexBufferLayout>::new("Layout 1");
    inst_layout_pin.connect(inst_buffer_layout);
    pipeline.vertex_buffer_layouts.push(inst_layout_pin);

    let pipeline_node = graph.add_node(pipeline);

    let render_size = graph.add_node(IrnRenderSize);

    let mut uninit_depth = IrnUninitializedImage::new(wgpu::TextureFormat::Depth32Float);
    uninit_depth.input_pins.size.connect(render_size);
    let uninit_depth_node = graph.add_node(uninit_depth);

    let mut depth_attachment = IrnDepthStencilAttachment::default();
    depth_attachment.input_pins.image.connect(uninit_depth_node);
    let clear_depth = IrnConstant::new(values::prelude::FloatValue(1.0));
    let clear_depth_node = graph.add_node(clear_depth);
    let clear_depth_pin = depth_attachment.input_pins.clear_depth.insert(InputPin::new("clear_depth"));
    clear_depth_pin.connect(clear_depth_node);
    let depth_attachment_node = graph.add_node(depth_attachment);

    let mut init_color = IrnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
    init_color.input_pins.size.connect(render_size);
    let init_color_node = graph.add_node(init_color);

    let mut color_attachment = IrnColorAttachment::default();
    color_attachment.input_pins.image.connect(init_color_node);
    let clear_color = IrnConstant::new(values::prelude::ColorValue { r: 0.1, g: 0.2, b: 0.3, a: 1.0 });
    let clear_color_node = graph.add_node(clear_color);
    let clear_color_pin = color_attachment.input_pins.clear_color.insert(InputPin::new("clear_color"));
    clear_color_pin.connect(clear_color_node);
    let color_attachment_node = graph.add_node(color_attachment);

    let mut render_pass = IrnRenderPass::new(None, vec![], 3);
    render_pass.pipeline.connect(pipeline_node);
    render_pass.render_size.connect(render_size);
    let depth_pin = render_pass.depth_stencil_attachment.insert(InputPin::new("depth_stencil_attachment"));
    depth_pin.connect(depth_attachment_node);

    let mut ca_pin = InputPin::new("Color Attachment 0");
    ca_pin.connect(color_attachment_node);
    render_pass.color_attachments.push(ca_pin);
    let mut vb_pin = InputPin::<DtyVertexBuffer>::new("Vertex Buffer 0");
    vb_pin.connect(v_buffer);
    render_pass.vertex_buffers.push(vb_pin);

    let mut inst_buf_pin = InputPin::<DtyVertexBuffer>::new("Vertex Buffer 1");
    inst_buf_pin.connect(inst_buffer);
    render_pass.vertex_buffers.push(inst_buf_pin);

    let instance_end_node = graph.add_node(IrnConstant::new(UintValue(9)));
    let mut instance_end_pin = InputPin::<DtyUint>::new("instance_end");
    instance_end_pin.connect(instance_end_node);
    render_pass.instance_end = Some(instance_end_pin);

    render_pass.index_buffer.connect(i_buffer);
    let output = graph.add_node(render_pass);
    graph.set_output(output);

    Ok(Ir::from_node(graph))
}
