mod fullscreen_pipeline;
use fullscreen_pipeline::*;
use runtime_graph::{RuntimeGraphDesc, UboLayoutDesc};
use variables::{Blackboard, Variable};
pub mod webcam;
use wgpu::{Color, TextureViewDescriptor};
mod texture_blitter;
use texture_blitter::TextureBlitter;

#[derive(Debug, Default)]
pub struct PreviewRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub struct Runtime {
    fullscreen_pipeline: FullscreenPipeline,
    last_render_time: f32,
    internal_variables: Blackboard, // TODO we shouldn't use the Variable type because we don't care about metadata, only data

    output_texture: Option<wgpu::Texture>,
    swapchain_format: wgpu::TextureFormat,
    output_blitter: TextureBlitter,
}

impl Runtime {
    pub fn new(ctx: &WgpuContext, graph: &RuntimeGraphDesc) -> Option<Self> {
        let swapchain_capabilities = ctx.surface.get_capabilities(&ctx.adapter);
        let swapchain_format = swapchain_capabilities.formats[0];

        let mut internal_variables = Blackboard::new();
        internal_variables.set(
            "delta_time".to_owned(),
            Variable {
                name: "Delta Time".to_owned(),
                content: Box::new(variables::Float {
                    data: variables::FloatData(0.0),
                    metadata: variables::FloatMetadata::default(),
                }),
            },
        );
        internal_variables.set(
            "frame_index".to_owned(),
            Variable {
                name: "Frame Index".to_owned(),
                content: Box::new(variables::Int {
                    data: variables::IntData(0),
                    metadata: variables::IntMetadata::default(),
                }),
            },
        );

        let fullscreen_pipeline =
            FullscreenPipeline::new(ctx, &swapchain_format, &graph.fullscreen_pipeline)?; // TODO should the swapchain_format be part of the ctx?

        Some(Runtime {
            fullscreen_pipeline,
            last_render_time: 0.0,
            internal_variables,
            output_texture: None,
            swapchain_format,
            output_blitter: TextureBlitter::new(&ctx.device, swapchain_format),
        })
    }

    fn update_output_texture_ifn(&mut self, ctx: &WgpuContext, w: u32, h: u32) {
        let output_texture_dirty = match &self.output_texture {
            None => true,
            Some(tex) => tex.width() != w || tex.height() != h,
        };
        if output_texture_dirty {
            self.output_texture = Some(ctx.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Output texture"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.swapchain_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            }));
        }
    }

    pub fn update(&mut self, blackboard: &mut Blackboard) {
        // TODO make a method on blackboard to access the content of a specific type
        let time_is_paused = blackboard
            .get_mut("/Coollab/time_is_paused")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<variables::Bool>()
            .unwrap()
            .data
            .0
            != 0;
        if !time_is_paused {
            self.internal_variables
                .get_mut("frame_index")
                .unwrap()
                .content
                .as_any_mut()
                .downcast_mut::<variables::Int>()
                .unwrap()
                .data
                .0 += 1; // TODO we should update it whenever we render, even if time is paused. And we should not reset it when recreating the Runtime, just like Time is not reset
            blackboard
                .get_mut("/Coollab/time")
                .unwrap()
                .content
                .as_any_mut()
                .downcast_mut::<variables::Float>()
                .unwrap()
                .data
                .0 += 0.016; // TODO use real delta time
        }
        let new_time = blackboard
            .get_mut("/Coollab/time")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<variables::Float>()
            .unwrap()
            .data
            .0;
        self.internal_variables
            .get_mut("delta_time")
            .unwrap()
            .content
            .as_any_mut()
            .downcast_mut::<variables::Float>()
            .unwrap()
            .data
            .0 = new_time - self.last_render_time;
        self.last_render_time = new_time;
    }

    pub fn draw(
        &mut self,
        ctx: &WgpuContext,
        blackboard: &Blackboard,
        preview_rect: &PreviewRect,
    ) -> Option<()> {
        let frame = ctx.surface.get_current_texture().ok()?; // Exit as early as possible if no texture is available for rendering

        let render_size = glam::Vec2::new(preview_rect.w, preview_rect.h);
        for bind_group_data in &self.fullscreen_pipeline.bind_group_datas {
            match bind_group_data {
                BindGroupData::UniformBuffer { buffer, sources } => {
                    let mut buffer_data = Vec::<u8>::new();
                    // TODO only set the variables if they changed, and instead of updating the whole buffer, just update the one var that changed, no need to recreate the whole buffer CPU-side
                    for uniform in sources {
                        // Check if we need some padding
                        assert!(uniform.offset as usize >= buffer_data.len());
                        let delta = uniform.offset as usize - buffer_data.len();
                        buffer_data.extend_from_slice(&vec![0u8; delta]);
                        //
                        buffer_data.extend_from_slice(match &uniform.source {
                            runtime_graph::UniformSourceDesc::BlackboardVariable { id } => {
                                blackboard.get(id)?.content.as_bytes()
                            }
                            runtime_graph::UniformSourceDesc::InternalVariable { id } => {
                                self.internal_variables.get(id)?.content.as_bytes()
                            }
                            runtime_graph::UniformSourceDesc::RenderSize => {
                                bytemuck::bytes_of(&render_size)
                            }
                        });
                    }

                    ctx.queue.write_buffer(
                        // TODO use a staging buffer (https://sotrh.github.io/learn-wgpu/beginner/tutorial6-uniforms/#a-controller-for-our-camera)
                        buffer,
                        0,
                        &buffer_data,
                    );
                }
                BindGroupData::Texture2D { .. } => {
                    // Nothing to do since the texture data is only uploaded once for now
                }
            }
        }
        self.update_output_texture_ifn(ctx, preview_rect.w as u32, preview_rect.h as u32);
        let output_texture = self.output_texture.as_ref().unwrap(); // unwrap() is safe because update_output_texture_ifn() ensures the texture is created
        let output_view = output_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &output_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(Color {
                            r: 0.,
                            g: 0.,
                            b: 0.,
                            a: 0.,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            self.fullscreen_pipeline.render(&mut rpass);
        }

        self.output_blitter.copy(
            &ctx.device,
            &mut encoder,
            &output_view,
            &frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default()),
            preview_rect.x,
            preview_rect.y,
            preview_rect.w,
            preview_rect.h,
        );

        ctx.queue.submit(Some(encoder.finish()));
        frame.present();
        Some(())
    }
}

pub struct WgpuContext<'a> {
    surface: wgpu::Surface<'a>,
    texture: wgpu::Texture,
    texture_size: wgpu::Extent3d,
    texture_bind_group: wgpu::BindGroup,
    gradient_compute_pipeline: wgpu::ComputePipeline,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    bind_group1_layout: wgpu::BindGroupLayout, // TODO remove all unused fields
    bind_group0: wgpu::BindGroup,
    adapter: wgpu::Adapter,
}

// // We need this for Rust to store our data correctly for the shaders
// #[repr(C)]
// // This is so we can store this in a buffer
// #[derive(Debug, Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
// struct ColorGradientUniform {
//     stop_count: u32,
//     texture_size: u32,
// }

impl<'a> WgpuContext<'a> {
    pub async fn new(
        window: impl for<'window> Into<wgpu::SurfaceTarget<'window>>,
        width: u32,
        height: u32,
    ) -> Self {
        // let size = window.inner_size().unwrap();

        let instance = wgpu::Instance::default();

        let surface = instance.create_surface(window).unwrap();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                force_fallback_adapter: false,
                // Request an adapter which can render to our surface
                compatible_surface: Some(&surface),
            })
            .await
            .expect("Failed to find an appropriate adapter");

        // Create the logical device and command queue
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: None,
                experimental_features: Default::default(),
                memory_hints: Default::default(),
                trace: Default::default(),
                required_features: wgpu::Features::empty(),
                required_limits: adapter.limits(),
            })
            .await
            .expect("Failed to create device");

        // Gradient Texture
        // let colors: [[u8; 4]; 5] = [
        //     [255, 0, 0, 255],     // red
        //     [0, 255, 0, 255],     // green
        //     [0, 0, 255, 255],     // blue
        //     [255, 255, 0, 255],   // yellow
        //     [255, 120, 255, 255], // magenta
        // ];
        // let color_bytes: &[u8] = bytemuck::cast_slice(&colors);

        let texture_size = wgpu::Extent3d {
            width: 255,
            height: 1,
            depth_or_array_layers: 1,
        };

        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Gradient Color Texture"),
            size: texture_size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D1,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
        });

        // // 4. Upload CPU data
        // queue.write_texture(
        //     wgpu::TexelCopyTextureInfo {
        //         texture: &texture,
        //         mip_level: 0,
        //         origin: wgpu::Origin3d::ZERO,
        //         aspect: wgpu::TextureAspect::All,
        //     },
        //     color_bytes,
        //     wgpu::TexelCopyBufferLayout {
        //         offset: 0,
        //         bytes_per_row: Some(4 * texture_size.width),
        //         rows_per_image: None,
        //     },
        //     texture_size,
        // );

        // 5. Create view
        let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        // We don't need to configure the texture view much, so let's
        // let wgpu define it.
        let texture_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        // Create compute shader module
        let cs_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Fill Texture Compute Shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("fill_texture.wgsl").into()),
        });

        // Compute pipeline
        let gradient_compute_pipeline =
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("Gradient compute pipeline"),
                layout: None, // let wgpu create a default pipeline layout
                module: &cs_module,
                entry_point: Some("cs_main"),
                compilation_options: Default::default(),
                cache: None,
            });

        // Bind group
        let bind_group0_layout = gradient_compute_pipeline.get_bind_group_layout(0);

        let bind_group0 = device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &bind_group0_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&texture_view),
            }],
            label: Some("compute_bind_group0"),
        });

        // Bind group
        let bind_group1_layout = gradient_compute_pipeline.get_bind_group_layout(1);
        // println!("{:?}", bind_group1_layout);
        // let bind_group1_layout =
        //     device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        //         label: Some("Bind Group Layout"),
        //         entries: &[
        //             wgpu::BindGroupLayoutEntry {
        //                 binding: 0,
        //                 visibility: wgpu::ShaderStages::COMPUTE,
        //                 ty: wgpu::BindingType::Buffer {
        //                     ty: wgpu::BufferBindingType::Storage { read_only: true },
        //                     has_dynamic_offset: false,
        //                     min_binding_size: None,
        //                 },
        //                 count: None,
        //             },
        //             wgpu::BindGroupLayoutEntry {
        //                 binding: 1,
        //                 visibility: wgpu::ShaderStages::COMPUTE,
        //                 ty: wgpu::BindingType::Buffer {
        //                     ty: wgpu::BufferBindingType::Storage { read_only: true },
        //                     has_dynamic_offset: false,
        //                     min_binding_size: None,
        //                 },
        //                 count: None,
        //             },
        //             wgpu::BindGroupLayoutEntry {
        //                 binding: 2,
        //                 visibility: wgpu::ShaderStages::COMPUTE,
        //                 ty: wgpu::BindingType::Buffer {
        //                     ty: wgpu::BufferBindingType::Uniform,
        //                     has_dynamic_offset: false,
        //                     min_binding_size: None,
        //                 },
        //                 count: None,
        //             },
        //         ],
        //     });

        let texture_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            multisampled: false,
                            view_dimension: wgpu::TextureViewDimension::D1,
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        // This should match the filterable field of the
                        // corresponding Texture entry above.
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
                label: Some("texture_bind_group_layout"),
            });

        let texture_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &texture_bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&texture_sampler),
                },
            ],
            label: Some("diffuse_bind_group"),
        });

        let swapchain_capabilities = surface.get_capabilities(&adapter);
        let swapchain_format = swapchain_capabilities.formats[0];

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: swapchain_format,
            width,
            height,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: swapchain_capabilities.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        WgpuContext {
            adapter,
            surface,
            device,
            queue,
            config,
            texture,
            texture_size,
            texture_bind_group,
            gradient_compute_pipeline,
            bind_group1_layout,
            bind_group0,
        }
    }

    // pub fn update_gradient_texture(&mut self, color_gradient: &ColorGradient) {
    //     let sorted: Vec<_> = {
    //         let mut v = color_gradient.stops.clone();
    //         v.sort_by(|a, b| a.position.partial_cmp(&b.position).unwrap());
    //         v
    //     };
    //     let position_data: Vec<f32> = sorted.iter().map(|e| e.position).collect();
    //     let color_data: Vec<[f32; 4]> = sorted
    //         .iter()
    //         .map(|e| [e.color.r, e.color.g, e.color.b, e.color.a])
    //         .collect();

    //     // TODO store buffers and bind group somewhere and just update data
    //     // Create the GPU buffer
    //     let position_buffer = self
    //         .device
    //         .create_buffer_init(&wgpu::util::BufferInitDescriptor {
    //             label: Some("Float Buffer"),
    //             contents: bytemuck::cast_slice(&position_data),
    //             usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, // COPY_DST allows updating later
    //         });
    //     let color_buffer = self
    //         .device
    //         .create_buffer_init(&wgpu::util::BufferInitDescriptor {
    //             label: Some("Float Buffer"),
    //             contents: bytemuck::cast_slice(&color_data),
    //             usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, // COPY_DST allows updating later
    //         });
    //     let uniform_buffer = self
    //         .device
    //         .create_buffer_init(&wgpu::util::BufferInitDescriptor {
    //             label: Some("Camera Buffer"),
    //             contents: bytemuck::cast_slice(&[ColorGradientUniform {
    //                 stop_count: color_gradient.stops.len() as u32,
    //                 texture_size: self.texture_size.width,
    //             }]),
    //             usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
    //         });

    //     let bind_group1 = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
    //         layout: &self.bind_group1_layout,
    //         entries: &[
    //             wgpu::BindGroupEntry {
    //                 binding: 0,
    //                 resource: position_buffer.as_entire_binding(),
    //             },
    //             wgpu::BindGroupEntry {
    //                 binding: 1,
    //                 resource: color_buffer.as_entire_binding(),
    //             },
    //             wgpu::BindGroupEntry {
    //                 binding: 2,
    //                 resource: uniform_buffer.as_entire_binding(),
    //             },
    //         ],
    //         label: Some("compute_bind_group1"),
    //     });

    //     // Dispatch compute shader
    //     let mut encoder = self
    //         .device
    //         .create_command_encoder(&wgpu::CommandEncoderDescriptor {
    //             label: Some("Compute Encoder"),
    //         });

    //     {
    //         let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
    //             label: Some("Compute Pass"),
    //             timestamp_writes: None,
    //         });
    //         cpass.set_pipeline(&self.gradient_compute_pipeline);
    //         cpass.set_bind_group(0, &self.bind_group0, &[]);
    //         cpass.set_bind_group(1, &bind_group1, &[]);
    //         cpass.dispatch_workgroups(255, 1, 1); // 5 threads, one per texel
    //     }

    //     self.queue.submit(Some(encoder.finish()));
    // }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.surface.configure(&self.device, &self.config)
    }
}
