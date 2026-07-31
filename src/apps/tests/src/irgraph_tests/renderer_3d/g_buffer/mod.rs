use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::{
    convert_depth_to_image, initial_color_attachment, initial_depth_stencil_attachment,
    side_by_side,
};
use runtime::operations::{prelude::ShaderStage, wgpu};
use values::prelude::*;

pub fn test() -> Result<Ir> {
    let mut ctx = IrConstructionCtx::default();
    let mut graph = IrnGraph::new();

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

    let vertex_buffer_layout = graph.add_node(IrnVertexBufferLayout::new(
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
    let vertex_buffer = {
        let mut vertex_buffer = IrnVertexBuffer::new();
        vertex_buffer.data = vertices;
        graph.add_node(vertex_buffer)
    };
    let index_count = indices.len() as u32;
    let index_buffer = {
        let mut index_buffer = IrnIndexBuffer::new();
        index_buffer.data = indices;
        graph.add_node(index_buffer)
    };

    let vertex = graph.add_node(IrnShaderModule::wgsl(
        include_str!("./vertex.wgsl"),
        ShaderStage::Vertex,
    ));
    let fragment = graph.add_node(IrnShaderModule::wgsl(
        include_str!("./fragment.wgsl"),
        ShaderStage::Fragment,
    ));

    let pipeline = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.color_targets = vec![
            wgpu::TextureFormat::Rgba8Unorm.into(),
            wgpu::TextureFormat::Rgba8Unorm.into(),
        ];
        pipeline.depth_stencil_state = Some(default_depth_stencil_state(
            wgpu::TextureFormat::Depth32Float,
        ));
        pipeline.vertex_shader.connect(vertex);
        pipeline.fragment_shader.connect(fragment);
        pipeline.add_vertex_buffer_layout(vertex_buffer_layout);
        graph.add_node(pipeline)
    };

    // The g-buffer and lit-composite passes render into squares (height x height)
    // so each cube reads undistorted; the four side-by-side strips then fill the
    // 4*height-wide render size (set in `g_buffer.json5`).
    let square_size = {
        let mut render_size_pin = InputPin::new("render_size");
        render_size_pin.connect(graph.add_node(IrnRenderSize));
        graph.add_node(IrnRenderSizeExpression {
            label: Some("Square (height x height)".into()),
            render_size: IrRenderSize {
                width: Some("$HEIGHT".to_string()),
                height: Some("$HEIGHT".to_string()),
                render_size: Some(render_size_pin),
                variables: vec![],
            },
        })
    };

    let depth_stencil_attachment = initial_depth_stencil_attachment(
        &mut graph,
        square_size,
        wgpu::TextureFormat::Depth32Float,
    );

    let transparent = ColorValue {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    };
    let color_attachment_albedo = initial_color_attachment(
        &mut graph,
        square_size,
        wgpu::TextureFormat::Rgba8Unorm,
        transparent,
    );
    let color_attachment_normal = initial_color_attachment(
        &mut graph,
        square_size,
        wgpu::TextureFormat::Rgba8Unorm,
        transparent,
    );

    let gbuffer_pass = {
        let mut render_pass = IrnRenderPass::new();
        render_pass.label = Some("G-Buffer Pass".into());
        render_pass.pipeline.connect(pipeline);
        render_pass.render_size.connect(square_size);
        render_pass.set_depth_stencil_attachment(depth_stencil_attachment);
        render_pass.add_color_attachment("albedo", color_attachment_albedo);
        render_pass.add_color_attachment("normal", color_attachment_normal);
        render_pass.add_vertex_buffer(vertex_buffer);
        render_pass.set_index_buffer(index_buffer);
        render_pass
            .vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(index_count))));
        graph.add_node(render_pass)
    };

    // Final full-screen pass
    let final_vertex = graph.add_node(IrnShaderModule::wgsl(
        include_str!("./final_vertex.wgsl"),
        ShaderStage::Vertex,
    ));
    let final_fragment = graph.add_node(IrnShaderModule::wgsl(
        include_str!("./final_fragment.wgsl"),
        ShaderStage::Fragment,
    ));

    let layout = graph.add_node(IrnBindGroupLayout {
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

    let final_pipeline = {
        let mut final_pipeline = IrnRenderPipeline::new();
        final_pipeline.color_targets = vec![wgpu::TextureFormat::Rgba8Unorm.into()];
        final_pipeline.add_bind_group_layout(0, layout.output_pin());
        final_pipeline.vertex_shader.connect(final_vertex);
        final_pipeline.fragment_shader.connect(final_fragment);
        graph.add_node(final_pipeline)
    };

    // The final pass resolves the G-buffer 1:1, so it never minifies and has no
    // use for the mip chain.
    let sampler = graph.add_node(IrNode::Constant(ConstantSource {
        value: runtime::operations::prelude::TextureSampling::Bilinear.to_value(),
    }));

    let color_attachment_final = initial_color_attachment(
        &mut graph,
        square_size,
        wgpu::TextureFormat::Rgba8Unorm,
        transparent,
    );

    let bind_group_final = {
        let mut bind_group = IrnBindGroup::new();
        bind_group.layout.connect(layout.output_pin());
        bind_group.add_entry("albedo_texture", gbuffer_pass.output_pin_named("albedo")?);
        bind_group.add_entry("normal_texture", gbuffer_pass.output_pin_named("normal")?);
        bind_group.add_entry("samp", sampler.output_pin().unwrap());
        graph.add_node(bind_group)
    };

    let final_pass = {
        let mut final_pass = IrnRenderPass::new();
        final_pass.label = Some("Final Pass".into());
        final_pass.add_bind_group(0, bind_group_final.output_pin());
        final_pass.pipeline.connect(final_pipeline);
        final_pass.render_size.connect(square_size);
        // Bufferless fullscreen triangle.
        final_pass
            .vertex_end
            .connect(graph.add_node(IrnConstant::new(UintValue(3))));
        final_pass.add_color_attachment("Final Color Attachment", color_attachment_final);
        graph.add_node(final_pass)
    };

    let depth_vis = {
        let mut depth_vis = convert_depth_to_image()?;
        depth_vis
            .input_pin("depth")?
            .connect(gbuffer_pass.output_pin_named("depth")?)?;
        graph.add_node(depth_vis)
    };

    // Show every g-buffer texture in the snapshot, next to the final composite:
    // four strips, `final | albedo | normal | depth`.
    let side_by_side = {
        let mut side_by_side = side_by_side(&mut ctx, 4)?;
        side_by_side
            .input_pin("image_0")?
            .connect(final_pass.output_pin_named("Final Color Attachment")?)?;
        side_by_side
            .input_pin("image_1")?
            .connect(gbuffer_pass.output_pin_named("albedo")?)?;
        side_by_side
            .input_pin("image_2")?
            .connect(gbuffer_pass.output_pin_named("normal")?)?;
        side_by_side
            .input_pin("image_3")?
            .connect(depth_vis.output_pin()?)?;
        graph.add_node(side_by_side)
    };
    graph.set_output(side_by_side.output_pin()?);

    Ok(ctx.finish(graph))
}
