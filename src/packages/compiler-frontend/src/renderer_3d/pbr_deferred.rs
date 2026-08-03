use crate::initial_color_attachment::initial_color_attachment;
use crate::initial_depth_stencil_attachment::initial_depth_stencil_attachment;
use crate::renderer_3d::model_parsing::{MeshData, TextureSource};
use crate::uniforms::connect_uniforms;
use compiler_backend::ir::{
    BindGroupLayout, BindGroupLayoutEntry, IntoIrNode, IntoOutputPin, IrNode, IrnBindGroup,
    IrnBindGroupLayout, IrnColorAttachment, IrnConstant, IrnDepthStencilAttachment, IrnFlatColor,
    IrnGraph, IrnLoadImage, IrnLoadImageFromMemory, IrnRenderPass, IrnRenderPipeline,
    IrnShaderModule, IrnUniformBuffer, IrnVertexBufferLayout, NodeHandle, UboFieldDesc,
    UboLayoutDesc, default_depth_stencil_state,
};
use runtime::operations::prelude::{DataType, DtyImageSize, ShaderStage, TextureSampling};
use runtime::operations::wgpu;
use values::prelude::{ColorValue, FloatValue, PathValue, UintValue};

pub fn compile_renderer(
    meshes: &[MeshData],
    graph: &mut IrnGraph,
    render_size: compiler_backend::ir::NodeRef<DtyImageSize>,
) -> Result<IrNode, String> {
    if meshes.is_empty() {
        return Err("Model has no meshes".into());
    }

    // 1. G-Buffer Shaders
    let g_buffer_vs = r#"
        struct VertexInput {
            @location(0) position: vec3<f32>,
            @location(1) normal: vec3<f32>,
            @location(2) uv: vec2<f32>,
            @location(3) tangent: vec3<f32>,
            @location(4) bitangent: vec3<f32>,
        };

        struct VertexOutput {
            @builtin(position) clip_position: vec4<f32>,
            @location(0) normal: vec3<f32>,
            @location(1) uv: vec2<f32>,
            @location(2) tangent: vec3<f32>,
            @location(3) bitangent: vec3<f32>,
        };

        @vertex
        fn main(model: VertexInput) -> VertexOutput {
            var out: VertexOutput;
            // Simple hardcoded perspective/view logic (same as blinn_phong test)
            let scaled = model.position * 0.5;
            // wgpu clips z outside [0, 1], so shift the model into that range.
            // Z must be inverted because +Z (closest to camera) maps to 0.0 (near) and -Z (furthest) maps to 1.0 (far)
            out.clip_position = vec4<f32>(scaled.xy, 0.5 - scaled.z, 1.0);
            out.normal = model.normal;
            out.uv = model.uv;
            out.tangent = model.tangent;
            out.bitangent = model.bitangent;
            return out;
        }
    "#;

    let g_buffer_fs = r#"
        struct VertexOutput {
            @builtin(position) clip_position: vec4<f32>,
            @location(0) normal: vec3<f32>,
            @location(1) uv: vec2<f32>,
            @location(2) tangent: vec3<f32>,
            @location(3) bitangent: vec3<f32>,
        };

        struct MaterialUniforms {
            base_color: vec4<f32>,
            emissive: vec4<f32>,
            metallic: f32,
            roughness: f32,
        };

        @group(0) @binding(0) var<uniform> material: MaterialUniforms;
        @group(0) @binding(1) var t_base_color: texture_2d<f32>;
        @group(0) @binding(2) var s_base_color: sampler;
        @group(0) @binding(3) var t_metallic_roughness: texture_2d<f32>;
        @group(0) @binding(4) var s_metallic_roughness: sampler;
        @group(0) @binding(5) var t_normal: texture_2d<f32>;
        @group(0) @binding(6) var s_normal: sampler;
        @group(0) @binding(7) var t_emissive: texture_2d<f32>;
        @group(0) @binding(8) var s_emissive: sampler;

        struct GBufferOutput {
            @location(0) albedo_metallic: vec4<f32>,
            @location(1) normal_roughness: vec4<f32>,
            @location(2) composite: vec4<f32>, // Emissive writes directly to final
        };

        @fragment
        fn main(in: VertexOutput) -> GBufferOutput {
            var out: GBufferOutput;
            
            let bc_tex = textureSample(t_base_color, s_base_color, in.uv);
            let mr_tex = textureSample(t_metallic_roughness, s_metallic_roughness, in.uv);
            let nm_tex = textureSample(t_normal, s_normal, in.uv);
            let em_tex = textureSample(t_emissive, s_emissive, in.uv);
            
            // Tangent space normal mapping
            let t = normalize(in.tangent);
            let b = normalize(in.bitangent);
            let n = normalize(in.normal);
            let tbn = mat3x3<f32>(t, b, n);
            let mapped_normal = normalize(tbn * (nm_tex.xyz * 2.0 - 1.0));

            out.albedo_metallic = vec4<f32>(material.base_color.rgb * bc_tex.rgb, material.metallic * mr_tex.b);
            out.normal_roughness = vec4<f32>(mapped_normal, material.roughness * mr_tex.g);
            out.composite = vec4<f32>(material.emissive.rgb * em_tex.rgb, 1.0);
            
            return out;
        }
    "#;

    let g_vs_node = graph.add_node(IrnShaderModule::wgsl(g_buffer_vs, ShaderStage::Vertex));
    let g_fs_node = graph.add_node(IrnShaderModule::wgsl(g_buffer_fs, ShaderStage::Fragment));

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

    let gbuffer_bgl = graph.add_node(IrnBindGroupLayout {
        label: Some("GBuffer Material Layout".into()),
        layout: BindGroupLayout {
            entries: vec![
                BindGroupLayoutEntry {
                    name: "material".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(48),
                        },
                        count: None,
                    },
                },
                BindGroupLayoutEntry {
                    name: "t_base_color".into(),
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
                    name: "s_base_color".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                },
                BindGroupLayoutEntry {
                    name: "t_metallic_roughness".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 3,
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
                    name: "s_metallic_roughness".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                },
                BindGroupLayoutEntry {
                    name: "t_normal".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 5,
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
                    name: "s_normal".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 6,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                },
                BindGroupLayoutEntry {
                    name: "t_emissive".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 7,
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
                    name: "s_emissive".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 8,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                },
            ],
        },
    });

    let gbuffer_pipeline = {
        let mut p = IrnRenderPipeline::new();
        p.label = Some("GBuffer".into());
        p.color_targets = vec![
            wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba8Unorm,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }
            .into(), // Albedo/Metallic
            wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }
            .into(), // Normal/Roughness
            wgpu::ColorTargetState {
                format: wgpu::TextureFormat::Rgba16Float,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            }
            .into(), // Composite (Emissive)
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
        p.vertex_shader.connect(g_vs_node.output_pin());
        p.fragment_shader.connect(g_fs_node.output_pin());
        p.add_vertex_buffer_layout(vertex_layout.output_pin());
        p.add_vertex_buffer_layout(normal_layout.output_pin());
        p.add_vertex_buffer_layout(uv_layout.output_pin());
        p.add_vertex_buffer_layout(tangent_layout.output_pin());
        p.add_vertex_buffer_layout(bitangent_layout.output_pin());
        p.add_bind_group_layout(0, gbuffer_bgl.output_pin());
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
        pass.render_size.connect(render_size.clone());
        pass.pipeline.connect(gbuffer_pipeline.output_pin());

        if let Some(prev) = current_pass {
            // Subsequent passes load from the previous pass
            let mut albedo = IrnColorAttachment::new();
            albedo
                .input_pins
                .image
                .connect(prev.output_pin_named("albedo").unwrap())
                .unwrap();
            pass.add_color_attachment("albedo", graph.add_node(albedo).output_pin());

            let mut normal = IrnColorAttachment::new();
            normal
                .input_pins
                .image
                .connect(prev.output_pin_named("normal").unwrap())
                .unwrap();
            pass.add_color_attachment("normal", graph.add_node(normal).output_pin());

            let mut composite = IrnColorAttachment::new();
            composite
                .input_pins
                .image
                .connect(prev.output_pin_named("composite").unwrap())
                .unwrap();
            pass.add_color_attachment("composite", graph.add_node(composite).output_pin());

            let mut depth = IrnDepthStencilAttachment::new();
            depth
                .input_pins
                .depth
                .connect(prev.output_pin_named("depth").unwrap())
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
                    render_size.clone(),
                    wgpu::TextureFormat::Rgba8Unorm,
                    transparent,
                ),
            );
            pass.add_color_attachment(
                "normal",
                initial_color_attachment(
                    graph,
                    render_size.clone(),
                    wgpu::TextureFormat::Rgba16Float,
                    transparent,
                ),
            );
            pass.add_color_attachment(
                "composite",
                initial_color_attachment(
                    graph,
                    render_size.clone(),
                    wgpu::TextureFormat::Rgba16Float,
                    transparent,
                ),
            );
            pass.set_depth_stencil_attachment(initial_depth_stencil_attachment(
                graph,
                render_size.clone(),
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

        let mut bg = IrnBindGroup::new();
        bg.layout.connect(gbuffer_bgl.output_pin());
        bg.add_entry("material", ubo_node.output_pin());

        let mut bind_texture =
            |tex_info: &Option<crate::renderer_3d::model_parsing::TextureInfo>,
             name: &str,
             fallback: ColorValue| {
                let t_name = format!("t_{name}");
                let s_name = format!("s_{name}");
                if let Some(info) = tex_info {
                    match &info.source {
                        TextureSource::File(path) => {
                            let path_val = graph.add_node(IrnConstant::new(PathValue::new(path)));
                            let mut load = IrnLoadImage::new();
                            load.input_pins.path.connect(path_val.output_pin());
                            let load_node = graph.add_node(load);
                            bg.add_entry(t_name, load_node.output_pin());
                        }
                        TextureSource::InMemory(bytes) => {
                            let mut load = IrnLoadImageFromMemory::new();
                            load.data = bytes.clone();
                            let load_node = graph.add_node(load);
                            bg.add_entry(t_name, load_node.output_pin());
                        }
                    }
                    let sampler = graph.add_node(IrnConstant::new(info.sampling));
                    bg.add_entry(s_name, sampler.output_pin());
                } else {
                    let color_val = graph.add_node(IrnConstant::new(fallback));
                    let mut flat = IrnFlatColor::new();
                    flat.input_pins.color.connect(color_val.output_pin());
                    flat.input_pins.size.connect(render_size.clone());
                    let flat_node = graph.add_node(flat);
                    bg.add_entry(t_name, flat_node.output_pin());
                    let sampler = graph.add_node(IrnConstant::new(TextureSampling::Nearest));
                    bg.add_entry(s_name, sampler.output_pin());
                }
            };

        bind_texture(
            &mesh.material.base_color_texture,
            "base_color",
            ColorValue {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
        );
        bind_texture(
            &mesh.material.metallic_roughness_texture,
            "metallic_roughness",
            ColorValue {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
        );
        bind_texture(
            &mesh.material.normal_texture,
            "normal",
            ColorValue {
                r: 0.5,
                g: 0.5,
                b: 1.0,
                a: 1.0,
            },
        );
        bind_texture(
            &mesh.material.emissive_texture,
            "emissive",
            ColorValue {
                r: 1.0,
                g: 1.0,
                b: 1.0,
                a: 1.0,
            },
        );

        pass.add_bind_group(0, graph.add_node(bg).output_pin());

        pass.add_vertex_buffer(mesh.positions.output_pin());
        pass.add_vertex_buffer(mesh.normals.output_pin());

        let uvs_node = mesh.uvs.unwrap_or_else(|| {
            let mut vbo = compiler_backend::ir::IrnVertexBuffer::new();
            vbo.data = vec![0.0f32; (mesh.vertex_count * 2) as usize];
            graph.add_node(vbo)
        });
        let tangents_node = mesh.tangents.unwrap_or_else(|| {
            let mut vbo = compiler_backend::ir::IrnVertexBuffer::new();
            vbo.data = vec![0.0f32; (mesh.vertex_count * 3) as usize];
            graph.add_node(vbo)
        });
        let bitangents_node = mesh.bitangents.unwrap_or_else(|| {
            let mut vbo = compiler_backend::ir::IrnVertexBuffer::new();
            vbo.data = vec![0.0f32; (mesh.vertex_count * 3) as usize];
            graph.add_node(vbo)
        });

        pass.add_vertex_buffer(uvs_node.output_pin());
        pass.add_vertex_buffer(tangents_node.output_pin());
        pass.add_vertex_buffer(bitangents_node.output_pin());

        if let Some(ibo) = &mesh.indices {
            pass.set_index_buffer(ibo.output_pin());
        }

        let exec = graph.add_node(IrnConstant::new(UintValue(mesh.element_count)));
        pass.vertex_end.connect(exec.output_pin());

        current_pass = Some(graph.add_node(pass));
    }

    let final_gbuffer = current_pass.unwrap();

    // 2. Deferred Lighting Pass
    let light_vs = r#"
        @vertex
        fn main(@builtin(vertex_index) in_vertex_index: u32) -> @builtin(position) vec4<f32> {
            // Fullscreen triangle
            let corner = vec2<f32>(
                f32((in_vertex_index << 1u) & 2u),
                f32(in_vertex_index & 2u),
            );
            return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
        }
    "#;

    let light_fs = r#"
        @group(0) @binding(0) var t_albedo: texture_2d<f32>;
        @group(0) @binding(1) var t_normal: texture_2d<f32>;

        @fragment
        fn main(@builtin(position) coord: vec4<f32>) -> @location(0) vec4<f32> {
            let tc = vec2<i32>(coord.xy);
            let albedo_met = textureLoad(t_albedo, tc, 0);
            let normal_rough = textureLoad(t_normal, tc, 0);

            let albedo = albedo_met.rgb;
            let n = normalize(normal_rough.rgb);
            
            // Background / empty space
            if (length(normal_rough.rgb) < 0.1) {
                return vec4<f32>(0.0, 0.0, 0.0, 0.0);
            }

            let light_dir = normalize(vec3<f32>(1.0, 1.0, 1.0));
            let ndotl = max(dot(n, light_dir), 0.0);
            
            // Extremely simplified lambert diffuse for now
            let diffuse = albedo * ndotl;
            let ambient = albedo * 0.1;
            
            return vec4<f32>(diffuse + ambient, 1.0);
        }
    "#;

    let l_vs_node = graph.add_node(IrnShaderModule::wgsl(light_vs, ShaderStage::Vertex));
    let l_fs_node = graph.add_node(IrnShaderModule::wgsl(light_fs, ShaderStage::Fragment));

    let light_bgl = graph.add_node(IrnBindGroupLayout {
        label: Some("Lighting Layout".into()),
        layout: BindGroupLayout {
            entries: vec![
                BindGroupLayoutEntry {
                    name: "t_albedo".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                },
                BindGroupLayoutEntry {
                    name: "t_normal".into(),
                    entry: wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                },
            ],
        },
    });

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
            }
            .into(),
        ];
        p.vertex_shader.connect(l_vs_node.output_pin());
        p.fragment_shader.connect(l_fs_node.output_pin());
        p.add_bind_group_layout(0, light_bgl.output_pin());
        graph.add_node(p)
    };

    let mut light_bg = IrnBindGroup::new();
    light_bg.layout.connect(light_bgl.output_pin());
    light_bg.add_entry(
        "t_albedo",
        final_gbuffer.output_pin_named("albedo").unwrap(),
    );
    light_bg.add_entry(
        "t_normal",
        final_gbuffer.output_pin_named("normal").unwrap(),
    );
    let light_bg_node = graph.add_node(light_bg);

    let mut light_pass = IrnRenderPass::new();
    light_pass.label = Some("Lighting".into());
    light_pass.render_size.connect(render_size.clone());
    light_pass.pipeline.connect(light_pipeline.output_pin());
    light_pass.add_bind_group(0, light_bg_node.output_pin());

    // Use the composite texture from the final gbuffer pass as the color attachment
    let mut out_attachment = IrnColorAttachment::new();
    out_attachment
        .input_pins
        .image
        .connect(final_gbuffer.output_pin_named("composite").unwrap())
        .unwrap();
    light_pass.add_color_attachment("out", graph.add_node(out_attachment).output_pin());

    let exec = graph.add_node(IrnConstant::new(UintValue(3))); // 3 vertices for fullscreen triangle
    light_pass.vertex_end.connect(exec.output_pin());

    Ok(light_pass.into_node())
}
