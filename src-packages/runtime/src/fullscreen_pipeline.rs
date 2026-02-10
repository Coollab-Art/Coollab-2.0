use crate::runtime_desc::*;
use crate::wgpu_context::WgpuContext;
use std::borrow::Cow;
use std::collections::HashMap;
use wgpu::util::DeviceExt;

pub struct FullscreenPipeline {
    pipeline: wgpu::RenderPipeline,
    bind_groups: Vec<wgpu::BindGroup>,
    // internal_render_targets: HashMap<String, wgpu::Texture>,
    pub bind_group_datas: Vec<BindGroupData>, // TODO the buffer should not be part of the pipeline (and / or rename this class FullscreenPass)
                                              // TODO share uniform buffers between passes? For example most of them need Time, Render Size, etc.
}

pub enum BindGroupData {
    UniformBuffer {
        buffer: wgpu::Buffer,
        sources: Vec<UniformDesc>,
    },
    Texture2D {
        // NB: These variables don't need to be used, they are just here to keep the resources alive
        _texture: wgpu::Texture,
        _sampler: wgpu::Sampler, // TODO don't store it here, but in a SamplerLibrary
        _view: wgpu::TextureView,
        _uniform_buffer: wgpu::Buffer, // To store width and height
    },
}

impl FullscreenPipeline {
    pub fn new(
        ctx: &WgpuContext,
        texture_format: &wgpu::TextureFormat,
        desc: &FullscreenPipelineDesc, // TODO rename type as FullscreenPipelineDesc to avoid confusion bu having 2 types with the same name in different modules
    ) -> Option<Self> {
        let device = &ctx.device;
        let queue = &ctx.queue;

        let frag_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: desc.fragment_source.clone(),
        });

        // TODO the ver_shader should be static since it's the same for all FullscreenPipelines
        let vert_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(
                // TODO use include_bytes instead of coding the shader here
                r#"
struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2f,
};

@vertex
fn vs_main(
    @builtin(vertex_index) in_vertex_index: u32,
) -> VertexOutput {
    // We use a trick explained here https://stackoverflow.com/a/59739538
    // to draw fullscreen with a single triangle.
    // This is supposed to be more efficient than two triangles

    var out: VertexOutput;
    const positions = array<vec2f, 3>(vec2f(-1., -1.), vec2f(3., -1.), vec2f(-1., 3.));
    let position = positions[in_vertex_index];
    out.clip_position = vec4<f32>(position, 0.0, 1.0);
    out.uv = 0.5 * position + vec2f(0.5);
    return out;
}
            "#,
            )),
        });

        let mut bind_group_layouts = Vec::<wgpu::BindGroupLayout>::new();
        let mut bind_group_datas = Vec::<BindGroupData>::new();
        let mut bind_groups = Vec::<wgpu::BindGroup>::new();

        for bind_group_desc in &desc.bind_groups {
            match &bind_group_desc.content {
                BindGroupContentDesc::UniformBuffer { size, uniforms } => {
                    let bind_group_layout =
                        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                            entries: &[wgpu::BindGroupLayoutEntry {
                                binding: 0,
                                visibility: wgpu::ShaderStages::FRAGMENT,
                                ty: wgpu::BindingType::Buffer {
                                    ty: wgpu::BufferBindingType::Uniform,
                                    has_dynamic_offset: false,
                                    min_binding_size: None,
                                },
                                count: None,
                            }],
                            label: Some("ubo_bind_group_layout"), // TODO
                        });

                    // TODO only init buffer size, no need to upload data right now
                    let buffer_data = vec![0u8; *size as usize];
                    let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("UBO Buffer"), // TODO
                        contents: &buffer_data,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    });

                    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        layout: &bind_group_layout,
                        entries: &[wgpu::BindGroupEntry {
                            binding: 0,
                            resource: buffer.as_entire_binding(),
                        }],
                        label: Some("ubo_bind_group"), // TODO
                    });

                    bind_group_layouts.push(bind_group_layout);
                    bind_group_datas.push(BindGroupData::UniformBuffer {
                        buffer,
                        sources: uniforms.clone(),
                    });
                    bind_groups.push(bind_group);
                }
                BindGroupContentDesc::Texture2D { source } => match source {
                    Texture2DSourceDesc::ImportFile { path } => {
                        // TODO make a texture library to avoid importing the same image twice
                        // TODO some of this code doesn't depend on the texture source and can be reused for the other sources
                        let img = image::open(path).unwrap().flipv();
                        let img_rgba = img.to_rgba8();
                        use image::GenericImageView;
                        let img_dimensions = img.dimensions();
                        println!("{img_dimensions:?}");
                        let texture_size = wgpu::Extent3d {
                            width: img_dimensions.0,
                            height: img_dimensions.1,
                            depth_or_array_layers: 1,
                        };
                        let img_texture = device.create_texture(&wgpu::TextureDescriptor {
                            size: texture_size,
                            mip_level_count: 1,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: wgpu::TextureFormat::Rgba8UnormSrgb,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING
                                | wgpu::TextureUsages::COPY_DST,
                            label: Some("diffuse_texture"), // TODO
                            view_formats: &[],
                        });
                        queue.write_texture(
                            wgpu::TexelCopyTextureInfo {
                                texture: &img_texture,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::All,
                            },
                            &img_rgba,
                            wgpu::TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(4 * img_dimensions.0),
                                rows_per_image: Some(img_dimensions.1),
                            },
                            texture_size,
                        );

                        let img_texture_view =
                            img_texture.create_view(&wgpu::TextureViewDescriptor::default());
                        let img_sampler = ctx.device.create_sampler(&wgpu::SamplerDescriptor {
                            // TODO this should be configurable
                            address_mode_u: wgpu::AddressMode::ClampToEdge,
                            address_mode_v: wgpu::AddressMode::ClampToEdge,
                            address_mode_w: wgpu::AddressMode::ClampToEdge,
                            mag_filter: wgpu::FilterMode::Linear,
                            min_filter: wgpu::FilterMode::Nearest,
                            mipmap_filter: wgpu::FilterMode::Nearest,
                            ..Default::default()
                        });

                        let uniform_buffer =
                            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("UBO Buffer"), // TODO
                                contents: bytemuck::cast_slice(&[
                                    img_dimensions.0 as f32,
                                    img_dimensions.1 as f32,
                                ]),
                                usage: wgpu::BufferUsages::UNIFORM /*| wgpu::BufferUsages::COPY_DST no need for this for now since the image never changes */,
                            });

                        let bind_group_layout =
                            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                                entries: &[
                                    wgpu::BindGroupLayoutEntry {
                                        binding: 0,
                                        visibility: wgpu::ShaderStages::FRAGMENT, // TODO should be customizable (e.g. for COMPUTE shaders) (EDIT: for now we are inside the FullscreenPipeline struct so we know it's always FRAGMENT)
                                        ty: wgpu::BindingType::Texture {
                                            multisampled: false,
                                            view_dimension: wgpu::TextureViewDimension::D2,
                                            sample_type: wgpu::TextureSampleType::Float {
                                                filterable: true,
                                            },
                                        },
                                        count: None,
                                    },
                                    wgpu::BindGroupLayoutEntry {
                                        binding: 1,
                                        visibility: wgpu::ShaderStages::FRAGMENT,
                                        // This should match the filterable field of the
                                        // corresponding Texture entry above.
                                        ty: wgpu::BindingType::Sampler(
                                            wgpu::SamplerBindingType::Filtering,
                                        ),
                                        count: None,
                                    },
                                    wgpu::BindGroupLayoutEntry {
                                        binding: 2,
                                        visibility: wgpu::ShaderStages::FRAGMENT,
                                        ty: wgpu::BindingType::Buffer {
                                            ty: wgpu::BufferBindingType::Uniform,
                                            has_dynamic_offset: false,
                                            min_binding_size: None,
                                        },
                                        count: None,
                                    },
                                ],
                                label: Some("texture_bind_group_layout"), // TODO
                            });

                        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                            layout: &bind_group_layout,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::TextureView(&img_texture_view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::Sampler(&img_sampler),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 2,
                                    resource: uniform_buffer.as_entire_binding(),
                                },
                            ],
                            label: Some("diffuse_bind_group"), // TODO
                        });

                        bind_group_layouts.push(bind_group_layout);
                        bind_group_datas.push(BindGroupData::Texture2D {
                            _texture: img_texture,
                            _sampler: img_sampler,
                            _view: img_texture_view,
                            _uniform_buffer: uniform_buffer,
                        });
                        bind_groups.push(bind_group);
                    }
                },
            }
        }

        let bind_group_layouts_refs = bind_group_layouts
            .iter()
            .collect::<Vec<&wgpu::BindGroupLayout>>(); // TODO can maybe be improved? 

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &bind_group_layouts_refs,
            push_constant_ranges: &[],
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None, // TODO add Label param, and reuse it as the frag and vert label (with suffix)
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &vert_shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &frag_shader,
                entry_point: desc.entry_point,
                targets: &[Some((*texture_format).into())],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        Some(FullscreenPipeline {
            pipeline,
            bind_groups,
            bind_group_datas,
        })
    }

    pub fn render(&self, render_pass: &mut wgpu::RenderPass) {
        render_pass.set_pipeline(&self.pipeline);
        let mut index = 0; // TODO should we assume that bing group index match the order of the Vec? In that case remove the bind_group_index from the RuntimeGraph descriptor
        for bind_group in &self.bind_groups {
            render_pass.set_bind_group(index, bind_group, &[]);
            index += 1;
        }
        render_pass.draw(0..3, 0..1);
    }
}
