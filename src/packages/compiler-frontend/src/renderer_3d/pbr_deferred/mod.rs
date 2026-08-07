use crate::bind_group_layouts::BindGroupLayouts;
use crate::glsl::{reflect_bind_group_layouts, reflect_ubo_layout};
use crate::initial_color_attachment::initial_color_attachment;
use crate::initial_depth_stencil_attachment::initial_depth_stencil_attachment;
use crate::renderer_3d::model_parsing::{MeshData, TextureSource};
use crate::uniforms::connect_uniforms;
use compiler_backend::ir::{
    default_depth_stencil_state, IntoIrNode, IntoOutputPin, IrNode, IrNodeView, IrnColorAttachment,
    IrnConstant, IrnDepthStencilAttachment, IrnFlatColor, IrnGraph, IrnLoadImage,
    IrnLoadImageFromMemory, IrnRenderPass, IrnRenderPipeline, IrnShaderModule, IrnUniformBuffer,
    IrnVertexBufferLayout, NodeHandle, NodeRef, UboFieldDesc, UboLayoutDesc, OutputPin,
    TypedAtConstruction,
};
use runtime::operations::prelude::{DataType, DtyImageSize, ShaderStage, TextureSampling, DtyMat4, DtyVec3};
use runtime::operations::wgpu;
use values::prelude::{ColorValue, FloatValue, PathValue, UintValue};

pub fn compile_renderer(
    meshes: &[MeshData],
    graph: &mut IrnGraph,
    render_size: NodeRef<DtyImageSize>,
    view_proj: compiler_backend::ir::OutputPin<DtyMat4>,
    eye_pos: compiler_backend::ir::OutputPin<DtyVec3>,
) -> Result<IrNode, String> {
    if meshes.is_empty() {
        return Err("Model has no meshes".into());
    }

    // 1. G-Buffer Pass
    const GBUFFER_VERTEX_SHADER_SOURCE: &str = include_str!("./gbuffer_vertex.wgsl");
    const GBUFFER_FRAGMENT_SHADER_SOURCE: &str = include_str!("./gbuffer_fragment.wgsl");

    let parsed_gbuffer_vertex_shader = naga::front::wgsl::parse_str(GBUFFER_VERTEX_SHADER_SOURCE).map_err(|e| format!("{:?}", e))?;
    let parsed_gbuffer_fragment_shader = naga::front::wgsl::parse_str(GBUFFER_FRAGMENT_SHADER_SOURCE).map_err(|e| format!("{:?}", e))?;

    let mut gbuffer_bgls = BindGroupLayouts::add_to_graph(
        graph,
        reflect_bind_group_layouts(&[
            (&parsed_gbuffer_vertex_shader, wgpu::ShaderStages::VERTEX),
            (&parsed_gbuffer_fragment_shader, wgpu::ShaderStages::FRAGMENT),
        ])
        .unwrap(),
        "GBuffer Material",
    );

    let gbuffer_vertex_shader = graph.add_node(IrnShaderModule::wgsl(GBUFFER_VERTEX_SHADER_SOURCE, ShaderStage::Vertex));
    let gbuffer_fragment_shader = graph.add_node(IrnShaderModule::wgsl(GBUFFER_FRAGMENT_SHADER_SOURCE, ShaderStage::Fragment));

    let vertex_layout = graph.add_node(IrnVertexBufferLayout::new(
        (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        }],
    ));
    let normal_layout = graph.add_node(IrnVertexBufferLayout::new(
        (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 1,
        }],
    ));
    let uv_layout = graph.add_node(IrnVertexBufferLayout::new(
        (2 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x2,
            offset: 0,
            shader_location: 2,
        }],
    ));
    let tangent_layout = graph.add_node(IrnVertexBufferLayout::new(
        (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 3,
        }],
    ));
    let bitangent_layout = graph.add_node(IrnVertexBufferLayout::new(
        (3 * std::mem::size_of::<f32>()) as wgpu::BufferAddress,
        wgpu::VertexStepMode::Vertex,
        vec![wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 4,
        }],
    ));

    let camera_ubo_layout = reflect_ubo_layout(&parsed_gbuffer_vertex_shader, "Camera").map_err(|e| format!("{:?}", e))?;

    let camera_ubo = graph.add_node({
        let mut ubo = IrnUniformBuffer::new(camera_ubo_layout);
        ubo.label = Some("CameraUniforms".into());
        ubo.input_pin("view_proj").map_err(|e| format!("{:?}", e))?.connect(view_proj).map_err(|e| format!("{:?}", e))?;
        ubo.input_pin("eye_pos").map_err(|e| format!("{:?}", e))?.connect(eye_pos).map_err(|e| format!("{:?}", e))?;
        ubo
    });

    let camera_bg = gbuffer_bgls.build_bind_group(
        graph,
        1,
        Some("Camera".into()),
        vec![
            ("camera".to_owned(), camera_ubo.output_pin().into_output_pin()),
        ],
    ).unwrap();

    let gbuffer_pipeline = {
        let mut p = IrnRenderPipeline::new();
        p.label = Some("GBuffer".into());
        p.color_targets = vec![
            wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }, // Albedo/Metallic
            wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }, // Normal/Roughness
            wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }, // Composite (Emissive)
        ];
        p.primitive = wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            polygon_mode: wgpu::PolygonMode::Fill,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        };
        p.depth_stencil_state = Some(wgpu::DepthStencilState {
            depth_write_enabled: Some(true),
            ..default_depth_stencil_state(wgpu::TextureFormat::Depth32Float)
        });
        p.vertex_shader.connect(gbuffer_vertex_shader.output_pin());
        p.fragment_shader.connect(gbuffer_fragment_shader.output_pin());
        p.add_vertex_buffer_layout(vertex_layout.output_pin());
        p.add_vertex_buffer_layout(normal_layout.output_pin());
        p.add_vertex_buffer_layout(uv_layout.output_pin());
        p.add_vertex_buffer_layout(tangent_layout.output_pin());
        p.add_vertex_buffer_layout(bitangent_layout.output_pin());
        gbuffer_bgls.connect_to_pipeline(&mut p);
        graph.add_node(p)
    };

    let ubo_layout_desc = UboLayoutDesc {
        size: 48,
        fields: vec![
            UboFieldDesc {
                name: "base_color".into(),
                offset: 0,
                data_type: DataType::Vec4,
            },
            UboFieldDesc {
                name: "emissive".into(),
                offset: 16,
                data_type: DataType::Vec4,
            },
            UboFieldDesc {
                name: "metallic".into(),
                offset: 32,
                data_type: DataType::Float,
            },
            UboFieldDesc {
                name: "roughness".into(),
                offset: 36,
                data_type: DataType::Float,
            },
        ],
    };

    let mut current_pass: Option<NodeHandle> = None;

    for (i, mesh) in meshes.iter().enumerate() {
        let mut pass = IrnRenderPass::new();
        pass.label = Some(format!("GBuffer {i}"));
        pass.render_size.connect(render_size);
        pass.pipeline.connect(gbuffer_pipeline);

        if let Some(prev) = current_pass {
            // Subsequent passes load from the previous pass
            let mut albedo = IrnColorAttachment::new();
            albedo
                .input_pins
                .image
                .connect(prev.output_pin_named("albedo").map_err(|e| format!("{:?}", e))?)
                .unwrap();
            pass.add_color_attachment("albedo", graph.add_node(albedo).output_pin());

            let mut normal = IrnColorAttachment::new();
            normal
                .input_pins
                .image
                .connect(prev.output_pin_named("normal").map_err(|e| format!("{:?}", e))?)
                .unwrap();
            pass.add_color_attachment("normal", graph.add_node(normal).output_pin());

            let mut composite = IrnColorAttachment::new();
            composite
                .input_pins
                .image
                .connect(prev.output_pin_named("composite").map_err(|e| format!("{:?}", e))?)
                .unwrap();
            pass.add_color_attachment("composite", graph.add_node(composite).output_pin());

            let mut depth = IrnDepthStencilAttachment::new();
            depth
                .input_pins
                .depth
                .connect(prev.output_pin_named("depth").map_err(|e| format!("{:?}", e))?)
                .unwrap();
            pass.set_depth_stencil_attachment(graph.add_node(depth).output_pin());
        } else {
            // First pass clears
            let transparent = ColorValue {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            };
            pass.add_color_attachment(
                "albedo",
                initial_color_attachment(
                    graph,
                    render_size,
                    wgpu::TextureFormat::Rgba8Unorm,
                    transparent,
                ),
            );
            pass.add_color_attachment(
                "normal",
                initial_color_attachment(
                    graph,
                    render_size,
                    wgpu::TextureFormat::Rgba16Float,
                    transparent,
                ),
            );
            pass.add_color_attachment(
                "composite",
                initial_color_attachment(
                    graph,
                    render_size,
                    wgpu::TextureFormat::Rgba16Float,
                    transparent,
                ),
            );
            pass.set_depth_stencil_attachment(initial_depth_stencil_attachment(
                graph,
                render_size,
                wgpu::TextureFormat::Depth32Float,
            ));
        }

        let mut ubo = IrnUniformBuffer::new(ubo_layout_desc.clone());
        let base_color = graph
            .add_node(IrnConstant::new(ColorValue {
                r: mesh.material.base_color[0],
                g: mesh.material.base_color[1],
                b: mesh.material.base_color[2],
                a: mesh.material.base_color[3],
            }))
            .output_pin()
            .into_output_pin();
        let emissive = graph
            .add_node(IrnConstant::new(ColorValue {
                r: mesh.material.emissive[0],
                g: mesh.material.emissive[1],
                b: mesh.material.emissive[2],
                a: 1.0,
            }))
            .output_pin()
            .into_output_pin();
        let metallic = graph
            .add_node(IrnConstant::new(FloatValue(mesh.material.metallic)))
            .output_pin()
            .into_output_pin();
        let roughness = graph
            .add_node(IrnConstant::new(FloatValue(mesh.material.roughness)))
            .output_pin()
            .into_output_pin();

        connect_uniforms(
            graph,
            &mut ubo,
            vec![
                ("base_color".into(), base_color),
                ("emissive".into(), emissive),
                ("metallic".into(), metallic),
                ("roughness".into(), roughness),
            ],
        )
        .unwrap();
        let ubo_node = graph.add_node(ubo);

        let mut bg_entries = vec![("material".to_owned(), ubo_node.output_pin().into_output_pin())];

        let mut bind_texture =
            |tex_info: &Option<crate::renderer_3d::model_parsing::TextureInfo>,
             name: &str,
             fallback: ColorValue,
             bg_entries: &mut Vec<(String, OutputPin<TypedAtConstruction>)>| {
                let t_name = format!("t_{name}");
                let s_name = format!("s_{name}");
                if let Some(info) = tex_info {
                    match &info.source {
                        TextureSource::File(path) => {
                            let path_val = graph.add_node(IrnConstant::new(PathValue::new(path)));
                            let mut load = IrnLoadImage::new();
                            load.input_pins.path.connect(path_val.output_pin());
                            let load_node = graph.add_node(load);
                            bg_entries.push((t_name, load_node.output_pin().into_output_pin()));
                        }
                        TextureSource::InMemory(bytes) => {
                            let mut load = IrnLoadImageFromMemory::new();
                            load.data = bytes.clone();
                            let load_node = graph.add_node(load);
                            bg_entries.push((t_name, load_node.output_pin().into_output_pin()));
                        }
                    }
                    let sampler = graph.add_node(IrnConstant::new(info.sampling));
                    bg_entries.push((s_name, sampler.output_pin().into_output_pin()));
                } else {
                    let color_val = graph.add_node(IrnConstant::new(fallback));
                    let mut flat = IrnFlatColor::new();
                    flat.input_pins.color.connect(color_val.output_pin());
                    flat.input_pins.size.connect(render_size);
                    let flat_node = graph.add_node(flat);
                    bg_entries.push((t_name, flat_node.output_pin().into_output_pin()));
                    let sampler = graph.add_node(IrnConstant::new(TextureSampling::Nearest));
                    bg_entries.push((s_name, sampler.output_pin().into_output_pin()));
                }
            };

        bind_texture(
            &mesh.material.base_color_texture,
            "base_color",
            ColorValue { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            &mut bg_entries
        );
        bind_texture(
            &mesh.material.metallic_roughness_texture,
            "metallic_roughness",
            ColorValue { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            &mut bg_entries
        );
        bind_texture(
            &mesh.material.normal_texture,
            "normal",
            ColorValue { r: 0.5, g: 0.5, b: 1.0, a: 1.0 },
            &mut bg_entries
        );
        bind_texture(
            &mesh.material.emissive_texture,
            "emissive",
            ColorValue { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
            &mut bg_entries
        );

        let bg = gbuffer_bgls.build_bind_group(graph, 0, Some("GBuffer".into()), bg_entries).unwrap();

        pass.add_bind_group(0, bg);
        pass.add_bind_group(1, camera_bg);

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

        let uvs_node = graph.add_node({
            let mut vbo = compiler_backend::ir::IrnVertexBuffer::new();
            vbo.label = Some("UV".into());
            vbo.data = mesh.uvs.clone().unwrap_or_else(|| vec![0.0f32; (mesh.vertex_count * 2) as usize]);
            vbo
        });
        pass.add_vertex_buffer(uvs_node.output_pin());

        let tangents_node = graph.add_node({
            let mut vbo = compiler_backend::ir::IrnVertexBuffer::new();
            vbo.label = Some("Tangent".into());
            vbo.data = mesh.tangents.clone().unwrap_or_else(|| vec![0.0f32; (mesh.vertex_count * 3) as usize]);
            vbo
        });
        pass.add_vertex_buffer(tangents_node.output_pin());

        let bitangents_node = graph.add_node({
            let mut vbo = compiler_backend::ir::IrnVertexBuffer::new();
            vbo.label = Some("Bitangent".into());
            vbo.data = mesh.bitangents.clone().unwrap_or_else(|| vec![0.0f32; (mesh.vertex_count * 3) as usize]);
            vbo
        });
        pass.add_vertex_buffer(bitangents_node.output_pin());

        if let Some(ibo_data) = &mesh.indices {
            let ibo_node = graph.add_node({
                let mut ibo = compiler_backend::ir::IrnIndexBuffer::new();
                ibo.data = ibo_data.clone();
                ibo
            });
            pass.set_index_buffer(ibo_node.output_pin());
        }

        let exec = graph.add_node(IrnConstant::new(UintValue(mesh.element_count)));
        pass.vertex_end.connect(exec.output_pin());

        current_pass = Some(graph.add_node(pass));
    }
    
    gbuffer_bgls.verify_all_bind_groups_created().map_err(|e| format!("{:?}", e))?;

    let final_gbuffer = current_pass.ok_or_else(|| "No current pass".to_string())?;

    // 2. Deferred Lighting Pass
    const LIGHTING_VERTEX_SHADER_SOURCE: &str = include_str!("./light_vertex.wgsl");
    const LIGHTING_FRAGMENT_SHADER_SOURCE: &str = include_str!("./light_fragment.wgsl");

    let parsed_lighting_vertex_shader = naga::front::wgsl::parse_str(LIGHTING_VERTEX_SHADER_SOURCE).map_err(|e| format!("{:?}", e))?;
    let parsed_lighting_fragment_shader = naga::front::wgsl::parse_str(LIGHTING_FRAGMENT_SHADER_SOURCE).map_err(|e| format!("{:?}", e))?;

    let mut light_bgls = BindGroupLayouts::add_to_graph(
        graph,
        reflect_bind_group_layouts(&[
            (&parsed_lighting_vertex_shader, wgpu::ShaderStages::VERTEX),
            (&parsed_lighting_fragment_shader, wgpu::ShaderStages::FRAGMENT),
        ])
        .unwrap(),
        "Lighting",
    );

    let lighting_vertex_shader = graph.add_node(IrnShaderModule::wgsl(LIGHTING_VERTEX_SHADER_SOURCE, ShaderStage::Vertex));
    let lighting_fragment_shader = graph.add_node(IrnShaderModule::wgsl(LIGHTING_FRAGMENT_SHADER_SOURCE, ShaderStage::Fragment));

    let light_pipeline = {
        let mut p = IrnRenderPipeline::new();
        p.label = Some("Lighting".into());
        p.color_targets = vec![
            wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: Some(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::One,
                        dst_factor: wgpu::BlendFactor::One,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::REPLACE,
                }),
                write_mask: wgpu::ColorWrites::ALL,
            },
        ];
        p.vertex_shader.connect(lighting_vertex_shader.output_pin());
        p.fragment_shader.connect(lighting_fragment_shader.output_pin());
        light_bgls.connect_to_pipeline(&mut p);
        graph.add_node(p)
    };

    let light_bg = light_bgls.build_bind_group(
        graph,
        0,
        Some("Lighting".into()),
        vec![
            ("t_albedo".to_owned(), final_gbuffer.output_pin_named("albedo").map_err(|e| format!("{:?}", e))?.into_output_pin()),
            ("t_normal".to_owned(), final_gbuffer.output_pin_named("normal").map_err(|e| format!("{:?}", e))?.into_output_pin()),
        ],
    ).unwrap();
    light_bgls.verify_all_bind_groups_created().map_err(|e| format!("{:?}", e))?;

    let mut light_pass = IrnRenderPass::new();
    light_pass.label = Some("Lighting".into());
    light_pass.render_size.connect(render_size);
    light_pass.pipeline.connect(light_pipeline.output_pin()); // I used output_pin() when linear
    light_pass.add_bind_group(0, light_bg);

    let mut out_attachment = IrnColorAttachment::new();
    out_attachment
        .input_pins
        .image
        .connect(final_gbuffer.output_pin_named("composite").map_err(|e| format!("{:?}", e))?)
        .unwrap();
    light_pass.add_color_attachment("out", graph.add_node(out_attachment).output_pin());

    let exec = graph.add_node(IrnConstant::new(UintValue(3)));
    light_pass.vertex_end.connect(exec.output_pin());

    Ok(light_pass.into_node())
}
