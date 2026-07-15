use crate::Result;
use compiler_backend::ir::*;
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

pub fn test() -> Result<Ir> {
    let mut graph = IrnGraph::default();

    // Cube mesh generator
    // Each vertex is structured as: [X, Y, Z,  Nx, Ny, Nz]
    // Where (X, Y, Z) is position and (Nx, Ny, Nz) is the surface normal.
    let mut vertices = vec![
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

    let mut indices = vec![
        0, 1, 2, 2, 3, 0, // Front face
        4, 5, 6, 6, 7, 4, // Back face
        8, 9, 10, 10, 11, 8, // Right face
        12, 13, 14, 14, 15, 12, // Left face
        16, 17, 18, 18, 19, 16, // Top face
        20, 21, 22, 22, 23, 20, // Bottom face
    ];

    let mut vertices2 = vertices.clone();
    for i in (0..vertices2.len()).step_by(6) {
        vertices2[i] += 0.5; // Offset X
        vertices2[i + 1] += 0.5; // Offset Y
        vertices2[i + 2] -= 0.5; // Offset Z (further away)
    }
    vertices.extend(vertices2);

    let mut indices2 = indices.clone();
    for idx in &mut indices2 {
        *idx += 24; // 24 vertices per cube
    }
    indices.extend(indices2);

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
        vec![
            wgpu::TextureFormat::Rgba8Unorm.into(),
            wgpu::TextureFormat::Rgba8Unorm.into(),
        ],
        Some(wgpu::TextureFormat::Depth32Float),
        vec![],
    );
    pipeline.vertex_shader.connect(vertex);
    pipeline.fragment_shader.connect(fragment);

    let mut vbl_pin = InputPin::new("Layout 0");
    vbl_pin.connect(v_buffer_layout);
    pipeline.vertex_buffer_layouts.push(vbl_pin);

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

    let mut init_albedo = IrnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
    init_albedo.input_pins.size.connect(render_size);
    let init_albedo_node = graph.add_node(init_albedo);

    let mut init_normal = IrnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
    init_normal.input_pins.size.connect(render_size);
    let init_normal_node = graph.add_node(init_normal);

    let clear_color = IrnConstant::new(values::prelude::ColorValue { r: 0.1, g: 0.2, b: 0.3, a: 1.0 });
    let clear_color_node = graph.add_node(clear_color);

    let mut color_attachment_albedo = IrnColorAttachment::default();
    color_attachment_albedo
        .input_pins
        .image
        .connect(init_albedo_node);
    let clear_color_pin = color_attachment_albedo.input_pins.clear_color.insert(InputPin::new("clear_color"));
    clear_color_pin.connect(clear_color_node);
    let color_attachment_albedo_node = graph.add_node(color_attachment_albedo);

    let mut color_attachment_normal = IrnColorAttachment::default();
    color_attachment_normal
        .input_pins
        .image
        .connect(init_normal_node);
    let clear_color_pin2 = color_attachment_normal.input_pins.clear_color.insert(InputPin::new("clear_color"));
    clear_color_pin2.connect(clear_color_node);
    let color_attachment_normal_node = graph.add_node(color_attachment_normal);

    let mut render_pass = IrnRenderPass::new(Some("G-Buffer Pass".into()), vec![], 3);
    render_pass.pipeline.connect(pipeline_node);
    render_pass.render_size.connect(render_size);
    let depth_pin = render_pass.depth_stencil_attachment.insert(InputPin::new("depth_stencil_attachment"));
    depth_pin.connect(depth_attachment_node);

    let mut albedo_pin = InputPin::new("albedo");
    albedo_pin.connect(color_attachment_albedo_node);
    render_pass.color_attachments.push(albedo_pin);

    let mut normal_pin = InputPin::new("normal");
    normal_pin.connect(color_attachment_normal_node);
    render_pass.color_attachments.push(normal_pin);

    let mut vb_pin = InputPin::new("Vertex Buffer 0");
    vb_pin.connect(v_buffer);
    render_pass.vertex_buffers.push(vb_pin);
    render_pass.index_buffer.connect(i_buffer);
    let _gbuffer_pass = graph.add_node(render_pass);

    // Final full-screen pass
    let final_vertex = graph.add_node(IrnShaderModule::wgsl(
        include_str!("./final_vertex.wgsl"),
        ShaderStage::Vertex,
    ));
    let final_fragment = graph.add_node(IrnShaderModule::wgsl(
        include_str!("./final_fragment.wgsl"),
        ShaderStage::Fragment,
    ));

    let layout_node = graph.add_node(IrnBindGroupLayout {
        label: Some("Final Pass Bind Group Layout".into()),
        layout: BindGroupLayout {
            entries: vec![
                BindGroupLayoutEntry {
                    name: "albedo_texture".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                },
                BindGroupLayoutEntry {
                    name: "normal_texture".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                },
                BindGroupLayoutEntry {
                    name: "samp".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                },
            ],
        },
    });

    let mut final_pipeline = IrnRenderPipeline::new(
        vec![wgpu::TextureFormat::Rgba8Unorm.into()],
        None,
        vec![Some(layout_node.output_pin())],
    );
    final_pipeline.vertex_shader.connect(final_vertex);
    final_pipeline.fragment_shader.connect(final_fragment);
    let final_pipeline_node = graph.add_node(final_pipeline);

    let sampler = graph.add_node(IrNode::Constant(ConstantSource {
        value: runtime::operations::prelude::InterpolationFilter::Linear.to_value(),
    }));

    let mut init_final = IrnUninitializedImage::new(wgpu::TextureFormat::Rgba8Unorm);
    init_final.input_pins.size.connect(render_size);
    let init_final_node = graph.add_node(init_final);

    let mut color_attachment_final = IrnColorAttachment::default();
    color_attachment_final.input_pins.image.connect(init_final_node);
    let clear_color_pin3 = color_attachment_final.input_pins.clear_color.insert(InputPin::new("clear_color"));
    clear_color_pin3.connect(clear_color_node);
    let color_attachment_final_node = graph.add_node(color_attachment_final);

    // TODO: the final pass reads the same textures the g-buffer pass wrote to,
    // but there's no explicit dependency edge yet (the bind group connects to
    // the IrnUninitializedImage nodes, not the g-buffer render pass output).
    // The user has a planned solution for this image-alias ordering problem.

    let bind_group_node_final = graph.add_node(IrnBindGroup::new(
        None,
        layout_node.output_pin(),
        vec![
            InputPin::new_connected("albedo_texture", init_albedo_node),
            InputPin::new_connected("normal_texture", init_normal_node),
            InputPin::new_connected("samp", sampler.output_pin().unwrap()),
        ],
    ));

    let mut final_pass = IrnRenderPass::new(
        Some("Final Pass".into()),
        vec![(0, bind_group_node_final.output_pin())],
        3,
    );
    final_pass.pipeline.connect(final_pipeline_node);
    final_pass.render_size.connect(render_size);

    let mut ca_final_pin = InputPin::new("Final Color Attachment");
    ca_final_pin.connect(color_attachment_final_node);
    final_pass.color_attachments.push(ca_final_pin);

    let output = graph.add_node(final_pass);
    graph.set_output(output);

    Ok(Ir::from_node(graph))
}
