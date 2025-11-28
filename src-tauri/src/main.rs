// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use rand::Rng;
use std::time::Duration;
use std::{borrow::Cow, sync::Mutex};
use tauri::{Emitter, Manager, RunEvent, WindowEvent, async_runtime::block_on};
use tauri::{Listener, WebviewWindow};
use wgpu::Color;
use wgpu::util::DeviceExt;
// mod Runtime::fullscreen_pipeline;
mod render_graph;
mod variables_store;
use variables_store::{ColorGradient, VariablesStore};

#[tauri::command]
fn set_variable(
    var_store: tauri::State<'_, Mutex<VariablesStore>>,
    wgpu_ctx: tauri::State<'_, Mutex<WgpuContext>>,
    name: String,
    value: ColorGradient,
) {
    let mut var_store = var_store.lock().unwrap();
    var_store.set(name, value);
    let mut wgpu_ctx = wgpu_ctx.lock().unwrap();
    wgpu_ctx.update_gradient_texture(var_store.get("test_color_gradient").unwrap());
}

struct AppState {
    playing: bool,
}

struct WgpuContext<'a> {
    surface: wgpu::Surface<'a>,
    render_pipeline: wgpu::RenderPipeline,
    texture: wgpu::Texture,
    texture_size: wgpu::Extent3d,
    texture_bind_group: wgpu::BindGroup,
    gradient_compute_pipeline: wgpu::ComputePipeline,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    bind_group1_layout: wgpu::BindGroupLayout,
    bind_group0: wgpu::BindGroup,
}

// We need this for Rust to store our data correctly for the shaders
#[repr(C)]
// This is so we can store this in a buffer
#[derive(Debug, Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct ColorGradientUniform {
    stop_count: u32,
    texture_size: u32,
}

impl<'a> WgpuContext<'a> {
    fn new(window: WebviewWindow) -> Self {
        let size = window.inner_size().unwrap();

        let instance = wgpu::Instance::default();

        let surface = instance.create_surface(window).unwrap();
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::default(),
            force_fallback_adapter: false,
            // Request an adapter which can render to our surface
            compatible_surface: Some(&surface),
        }))
        .expect("Failed to find an appropriate adapter");

        // Create the logical device and command queue
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: None,
            experimental_features: Default::default(),
            memory_hints: Default::default(),
            trace: Default::default(),
            required_features: wgpu::Features::empty(),
            required_limits: adapter.limits(),
        }))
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

        // Load the shaders from disk
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(
                r#"

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv1D: f32,
};
@vertex
fn vs_main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(i32(in_vertex_index) - 1);
    let y = f32(i32(in_vertex_index & 1u) * 2 - 1);
    out.clip_position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv1D = x * 0.5 + 0.5;
    return out;
}

@group(0) @binding(0)
var t_diffuse: texture_1d<f32>;
@group(0) @binding(1)
var s_diffuse: sampler;

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return textureSample(t_diffuse, s_diffuse, in.uv1D);
}
"#,
            )),
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[&texture_bind_group_layout],
            push_constant_ranges: &[],
        });

        let swapchain_capabilities = surface.get_capabilities(&adapter);
        let swapchain_format = swapchain_capabilities.formats[0];

        let render_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(swapchain_format.into())],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: swapchain_format,
            width: size.width,
            height: size.height,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: swapchain_capabilities.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        WgpuContext {
            surface,
            render_pipeline,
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

    fn update_gradient_texture(&mut self, color_gradient: &ColorGradient) {
        let sorted: Vec<_> = {
            let mut v = color_gradient.stops.clone();
            v.sort_by(|a, b| a.position.partial_cmp(&b.position).unwrap());
            v
        };
        let position_data: Vec<f32> = sorted.iter().map(|e| e.position).collect();
        let color_data: Vec<[f32; 4]> = sorted
            .iter()
            .map(|e| [e.color.r, e.color.g, e.color.b, e.color.a])
            .collect();

        // TODO store buffers and bind group somewhere and just update data
        // Create the GPU buffer
        let position_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Float Buffer"),
                contents: bytemuck::cast_slice(&position_data),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, // COPY_DST allows updating later
            });
        let color_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Float Buffer"),
                contents: bytemuck::cast_slice(&color_data),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, // COPY_DST allows updating later
            });
        let uniform_buffer = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Camera Buffer"),
                contents: bytemuck::cast_slice(&[ColorGradientUniform {
                    stop_count: color_gradient.stops.len() as u32,
                    texture_size: self.texture_size.width,
                }]),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });

        let bind_group1 = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout: &self.bind_group1_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: position_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: color_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: uniform_buffer.as_entire_binding(),
                },
            ],
            label: Some("compute_bind_group1"),
        });

        // Dispatch compute shader
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Compute Encoder"),
            });

        {
            let mut cpass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("Compute Pass"),
                timestamp_writes: None,
            });
            cpass.set_pipeline(&self.gradient_compute_pipeline);
            cpass.set_bind_group(0, &self.bind_group0, &[]);
            cpass.set_bind_group(1, &bind_group1, &[]);
            cpass.dispatch_workgroups(255, 1, 1); // 5 threads, one per texel
        }

        self.queue.submit(Some(encoder.finish()));
    }

    fn draw(&self, bob: i32) -> Option<()> {
        let frame = self.surface.get_current_texture().ok()?;
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    depth_slice: None,
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(Color {
                            r: bob as f64 / 100.,
                            g: bob as f64 / 100.,
                            b: bob as f64 / 100.,
                            a: 0.,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            // let half_width = frame.texture.size().width / 2;
            // let half_height = frame.texture.size().height / 2;
            // let x = (frame.texture.size().width - half_width) / 2;
            // let y = (frame.texture.size().height - half_height) / 2;

            // rpass.set_viewport(
            //     x as f32,
            //     y as f32,
            //     half_width as f32,
            //     half_height as f32,
            //     0.0,
            //     1.0,
            // );

            rpass.set_pipeline(&self.render_pipeline);
            rpass.set_bind_group(0, &self.texture_bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }

        self.queue.submit(Some(encoder.finish()));
        frame.present();
        Some(())
    }

    fn resize(&mut self, size: tauri::PhysicalSize<u32>) {
        self.config.width = size.width.max(1);
        self.config.height = size.height.max(1);
        self.surface.configure(&self.device, &self.config)
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self { playing: false }
    }
}

fn main() {
    let mut bob = 0;
    tauri::Builder::default()
        .setup(move |app| {
            let mut store = VariablesStore::default();
            store.set("test_color_gradient".to_owned(), ColorGradient::default());
            app.manage(Mutex::new(store));

            {
                let mut ctx = WgpuContext::new(app.get_webview_window("main").unwrap());
                // ctx.update_gradient_texture(&ColorGradient::default());
                app.manage(Mutex::new(ctx));
            }

            app.manage(Mutex::new(AppState::default()));

            let app_handle2 = app.handle().clone();
            app.listen("set_playing", move |event| {
                if let Ok(payload) = serde_json::from_str::<bool>(event.payload()) {
                    let guard = app_handle2.state::<Mutex<AppState>>();
                    let mut state = guard.lock().unwrap();
                    state.playing = payload;
                }
            });

            let app_handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                // A loop that takes output from the async process and sends it
                // to the webview via a Tauri Event
                loop {
                    tokio::time::sleep(Duration::from_millis(1)).await;

                    let wgpu_context = app_handle.state::<Mutex<WgpuContext>>();
                    let wgpu_context = wgpu_context.lock().unwrap();

                    let play = app_handle
                        .state::<Mutex<AppState>>()
                        .lock()
                        .unwrap()
                        .playing;
                    if play {
                        bob += 34987561;
                        bob %= 100;
                    }
                    let mut rng = rand::rng();
                    if rng.random_bool(1.0 / 100.0) {
                        // app_handle.emit("set_playing", !play).unwrap();
                    }

                    wgpu_context.draw(bob);
                }
            });

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![set_variable])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(move |app_handle, event| match event {
            RunEvent::WindowEvent {
                label: _,
                event: WindowEvent::Resized(size),
                ..
            } => {
                let context = app_handle.state::<Mutex<WgpuContext>>();
                let mut context = context.lock().unwrap();
                context.resize(size);
            }
            _ => (),
        });
}
