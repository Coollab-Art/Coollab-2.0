use crate::initial_color_attachment::initial_color_attachment;
use crate::initial_depth_stencil_attachment::initial_depth_stencil_attachment;
use crate::renderer_3d::model_parsing::MeshData;
use compiler_backend::ir::{
    IntoIrNode, IntoOutputPin, IrNode, IrNodeView, IrnConstant, IrnGraph, IrnRenderPass, IrnRenderPipeline, IrnShaderModule,
    IrnVertexBufferLayout, NodeHandle, NodeRef, default_depth_stencil_state,
};
use crate::glsl::{reflect_bind_group_layouts, reflect_ubo_layout};
use runtime::operations::prelude::{DtyImageSize, DtyMat4, DtyVec3, ShaderStage};
use runtime::operations::wgpu;
use values::prelude::{ColorValue, UintValue};

pub fn compile_renderer(
    meshes: &[MeshData],
    graph: &mut IrnGraph,
    render_size: NodeRef<DtyImageSize>,
    view_proj: compiler_backend::ir::OutputPin<DtyMat4>,
    eye_pos: compiler_backend::ir::OutputPin<DtyVec3>,
) -> Result<IrNode, String> {
    let vertex_shader_source = include_str!("./vertex.wgsl");
    let fragment_shader_source = include_str!("./fragment.wgsl");
    let parsed_vertex = naga::front::wgsl::parse_str(vertex_shader_source).map_err(|e| format!("{:?}", e))?;
    let parsed_fragment = naga::front::wgsl::parse_str(fragment_shader_source).map_err(|e| format!("{:?}", e))?;

    let mut bgls = crate::bind_group_layouts::BindGroupLayouts::add_to_graph(
        graph,
        reflect_bind_group_layouts(&[
            (&parsed_vertex, wgpu::ShaderStages::VERTEX),
            (&parsed_fragment, wgpu::ShaderStages::FRAGMENT),
        ])
        .unwrap(),
        "BlinnPhong",
    );

    let vertex_shader = graph.add_node({
        let mut n = IrnShaderModule::wgsl(vertex_shader_source, ShaderStage::Vertex);
        n.label = Some("BlinnPhong".into());
        n
    });
    let fragment_shader = graph.add_node({
        let mut n = IrnShaderModule::wgsl(fragment_shader_source, ShaderStage::Fragment);
        n.label = Some("BlinnPhong".into());
        n
    });

    let vertex_buffer_layout = graph.add_node({
        let mut l = IrnVertexBufferLayout::new(
            (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
            wgpu::VertexStepMode::Vertex,
            vec![wgpu::VertexAttribute {
                offset: 0,
                shader_location: 0,
                format: wgpu::VertexFormat::Float32x3,
            }],
        );
        l.label = Some("Position".into());
        l
    });

    let normal_buffer_layout = graph.add_node({
        let mut l = IrnVertexBufferLayout::new(
            (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
            wgpu::VertexStepMode::Vertex,
            vec![wgpu::VertexAttribute {
                offset: 0,
                shader_location: 1,
                format: wgpu::VertexFormat::Float32x3,
            }],
        );
        l.label = Some("Normal".into());
        l
    });

    let camera_ubo_layout = reflect_ubo_layout(&parsed_vertex, "Camera").map_err(|e| format!("{:?}", e))?;

    let camera_ubo_node = graph.add_node({
        let mut ubo = compiler_backend::ir::IrnUniformBuffer::new(camera_ubo_layout);
        ubo.label = Some("Camera UBO".into());
        ubo.input_pin("view_proj").map_err(|e| format!("{:?}", e))?.connect(view_proj).map_err(|e| format!("{:?}", e))?;
        ubo.input_pin("eye_pos").map_err(|e| format!("{:?}", e))?.connect(eye_pos).map_err(|e| format!("{:?}", e))?;
        ubo
    });

    let camera_bg = bgls
        .build_bind_group(
            graph,
            0,
            Some("Camera BG".into()),
            vec![("camera".to_owned(), camera_ubo_node.output_pin().into_output_pin())],
        )
        .unwrap();

    let pipeline_node = {
        let mut pipeline = IrnRenderPipeline::new();
        pipeline.label = Some("BlinnPhong".into());
        pipeline.vertex_shader.connect(vertex_shader.output_pin());
        pipeline.fragment_shader.connect(fragment_shader.output_pin());
        pipeline.primitive = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            polygon_mode: wgpu::PolygonMode::Fill,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        };
        pipeline.depth_stencil_state = Some(wgpu::DepthStencilState {
            depth_write_enabled: Some(true),
            ..default_depth_stencil_state(wgpu::TextureFormat::Depth32Float)
        });
        pipeline.color_targets.push(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        });
        pipeline.add_vertex_buffer_layout(vertex_buffer_layout.output_pin());
        pipeline.add_vertex_buffer_layout(normal_buffer_layout.output_pin());
        bgls.connect_to_pipeline(&mut pipeline);
        graph.add_node(pipeline)
    };

    if meshes.is_empty() {
        return Err("Model has no meshes".into());
    }

    let mut current_pass: Option<NodeHandle> = None;
    let mut last_pass = None;

    for (i, mesh) in meshes.iter().enumerate() {
        let is_last = i == meshes.len() - 1;

        let mut pass = IrnRenderPass::new();
        pass.label = Some(format!("BlinnPhong {i}"));
        pass.pipeline.connect(pipeline_node);
        pass.render_size.connect(render_size);

        let color_attachment = if let Some(prev) = &current_pass {
            let mut attachment = compiler_backend::ir::IrnColorAttachment::new();
            attachment
                .input_pins
                .image
                .connect(prev.output_pin_named("out").map_err(|e| format!("{:?}", e))?)
                .unwrap();
            graph.add_node(attachment)
        } else {
            initial_color_attachment(
                graph,
                render_size,
                wgpu::TextureFormat::Rgba8Unorm,
                ColorValue { r: 0.1, g: 0.1, b: 0.1, a: 1.0 },
            )
        };
        pass.add_color_attachment("out", color_attachment);

        let depth_attachment = if let Some(prev) = &current_pass {
            let mut attachment = compiler_backend::ir::IrnDepthStencilAttachment::new();
            attachment
                .input_pins
                .depth
                .connect(prev.output_pin_named("depth").map_err(|e| format!("{:?}", e))?)
                .unwrap();
            graph.add_node(attachment)
        } else {
            initial_depth_stencil_attachment(graph, render_size, wgpu::TextureFormat::Depth32Float)
        };
        pass.set_depth_stencil_attachment(depth_attachment);

        let positions_node = graph.add_node({
            let mut vbo = compiler_backend::ir::IrnVertexBuffer::new();
            vbo.label = Some("Position".into());
            vbo.data = mesh.positions.clone();
            vbo
        });
        pass.add_vertex_buffer(positions_node.output_pin());
        let normals_node = graph.add_node({
            let mut vbo = compiler_backend::ir::IrnVertexBuffer::new();
            vbo.label = Some("Normal".into());
            vbo.data = mesh.normals.clone();
            vbo
        });
        pass.add_vertex_buffer(normals_node.output_pin());
        
        if let Some(ibo_data) = &mesh.indices {
            let ibo_node = graph.add_node({
                let mut ibo = compiler_backend::ir::IrnIndexBuffer::new();
                ibo.data = ibo_data.clone();
                ibo
            });
            pass.set_index_buffer(ibo_node.output_pin());
        }

        pass.add_bind_group(0, camera_bg);

        let count_node = graph.add_node(IrnConstant::new(UintValue(mesh.element_count)));
        pass.vertex_end.connect(count_node.output_pin());

        if is_last {
            last_pass = Some(pass);
        } else {
            current_pass = Some(graph.add_node(pass));
        }
    }

    bgls.verify_all_bind_groups_created().map_err(|e| format!("{:?}", e))?;

    Ok(last_pass.ok_or_else(|| "No passes".to_string())?.into_node())
}
