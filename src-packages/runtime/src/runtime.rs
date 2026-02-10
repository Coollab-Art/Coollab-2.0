use crate::fullscreen_pipeline::*;
use crate::runtime_desc::*;
use crate::texture_blitter::TextureBlitter;
use crate::variables;
use crate::variables::{blackboard::Blackboard, variable::Variable};
use crate::wgpu_context::WgpuContext;
use std::ops::Deref;
use utils::Rect;
use wgpu::Color;

#[derive(Debug)]
pub struct PreviewRect(pub Rect<f32>);
impl Deref for PreviewRect {
    type Target = Rect<f32>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

pub struct Runtime {
    main_scene: Box<dyn Scene>, // TODO should be a mapping of Scenes to Output
    last_render_time: f32,
    internal_variables: Blackboard, // TODO we shouldn't use the Variable type because we don't care about metadata, only data
}

impl Default for Runtime {
    fn default() -> Self {
        let mut internal_variables = Blackboard::default();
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
        Self {
            main_scene: Box::new(DummyScene::default()),
            last_render_time: 0.,
            internal_variables,
        }
    }
}

impl Runtime {
    pub fn set_main_scene(&mut self, scene: Box<dyn Scene>) {
        self.main_scene = scene;
    }

    pub fn on_frame_begin(&mut self, blackboard: &mut Blackboard) {}
    pub fn on_frame_end(&mut self, blackboard: &mut Blackboard) {
        // Must update time after rendering, because on the first frame time, delta time should be 0 (as per! the ISF spec)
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

    pub fn render(
        &mut self, // mut because we render to an internal texture
        ctx: &WgpuContext,
        blackboard: &Blackboard,
        w: u32,
        h: u32,
    ) {
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Runtime::render()"),
            });
        self.main_scene.render(
            &mut encoder,
            ctx,
            blackboard,
            &self.internal_variables,
            w,
            h,
        );
        ctx.queue.submit([encoder.finish()]);
    }

    pub fn get_output_texture_view(&self) -> wgpu::TextureView {
        self.main_scene.get_output_texture_view()
    }
}

#[derive(Default)]
pub struct DummyScene {
    output_texture: Option<wgpu::Texture>,
}

impl Scene for DummyScene {
    fn on_frame_begin(&mut self, _blackboard: &mut Blackboard) {}
    fn on_frame_end(&mut self, _blackboard: &mut Blackboard) {}

    fn render(
        &mut self,
        _encoder: &mut wgpu::CommandEncoder,
        ctx: &WgpuContext,
        _blackboard: &Blackboard,
        _runtime_internal_variables: &Blackboard,
        _w: u32,
        _h: u32,
    ) {
        // Just need to ensure that the texture is created
        if self.output_texture.is_some() {
            return;
        }
        self.output_texture = Some(ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Dummy output texture"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        }));

        ctx.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: self.output_texture.as_ref().unwrap(),
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &[0, 0, 0, 0],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4),
                rows_per_image: Some(1),
            },
            wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
    }

    fn get_output_texture_view(&self) -> wgpu::TextureView {
        self.output_texture
            .as_ref()
            .unwrap()
            .create_view(&Default::default())
    }
}

pub struct IsfScene {
    fullscreen_pipeline: FullscreenPipeline,
    internal_variables: Blackboard, // TODO we shouldn't use the Variable type because we don't care about metadata, only data
    output_texture: Option<wgpu::Texture>,
}

// TODO should be renamed PreviewOutput? Or WindowOutput?
pub struct Output {
    // output_texture: Option<wgpu::Texture>,
    pub swapchain_format: wgpu::TextureFormat,
    output_blitter: TextureBlitter,
}

pub trait Scene: Send + Sync {
    fn on_frame_begin(&mut self, blackboard: &mut Blackboard); // TODO Maybe we should have before_render() and after_render() instead of update(). And if a scene wants to have an update rate independent of the rendering, then it just schedules its own tokio task. NB: render might be called multiple times in the same frame e.g. if we have several outputs for the same scene. But before/after_render will only be called once per frame
    fn on_frame_end(&mut self, blackboard: &mut Blackboard);
    fn render(
        &mut self, // mut because we render to an internal texture
        encoder: &mut wgpu::CommandEncoder,
        ctx: &WgpuContext,
        blackboard: &Blackboard,
        runtime_internal_variables: &Blackboard,
        w: u32,
        h: u32,
    );
    fn get_output_texture_view(&self) -> wgpu::TextureView; // TODO should maybe return an enum, because some scenes prefer to directly inject code into a shader instead of rendering to a texture (e.g. a solid color background)
}

impl IsfScene {
    pub fn new(
        ctx: &WgpuContext,
        graph: &RuntimeGraphDesc, // TODO should be called IsfSceneDesc
    ) -> Option<Self> {
        let mut internal_variables = Blackboard::default();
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

        let fullscreen_pipeline = FullscreenPipeline::new(
            ctx,
            &wgpu::TextureFormat::Rgba8Unorm, // TODO this choice of format is duplicated from creating the texture, should refactor
            &graph.fullscreen_pipeline,
        )?; // TODO should the swapchain_format be part of the ctx?

        Some(IsfScene {
            fullscreen_pipeline,
            internal_variables,
            output_texture: None,
        })
    }

    fn update_buffer_data(
        &mut self,
        ctx: &WgpuContext,
        blackboard: &Blackboard,
        runtime_internal_variables: &Blackboard,
        render_size: glam::Vec2,
    ) -> Option<()> {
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
                            UniformSourceDesc::BlackboardVariable { id } => {
                                blackboard.get(id)?.content.as_bytes()
                            }
                            UniformSourceDesc::SceneInternalVariable { id } => {
                                self.internal_variables.get(id)?.content.as_bytes()
                            }
                            UniformSourceDesc::RuntimeInternalVariable { id } => {
                                runtime_internal_variables.get(id)?.content.as_bytes()
                            }
                            UniformSourceDesc::RenderSize => bytemuck::bytes_of(&render_size),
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
        Some(())
    }

    fn update_output_texture_ifn(&mut self, ctx: &WgpuContext, w: u32, h: u32) {
        let output_texture_dirty = match &self.output_texture {
            None => true,
            Some(tex) => tex.width() != w || tex.height() != h,
        };
        if !output_texture_dirty {
            return;
        }
        self.output_texture = Some(ctx.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ISF output texture"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        }));
    }
}

impl Scene for IsfScene {
    fn on_frame_begin(&mut self, _blackboard: &mut Blackboard) {}
    fn on_frame_end(&mut self, blackboard: &mut Blackboard) {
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
        }
    }

    fn render(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        ctx: &WgpuContext,
        blackboard: &Blackboard,
        runtime_internal_variables: &Blackboard,
        w: u32,
        h: u32,
    ) {
        self.update_output_texture_ifn(ctx, w, h);
        self.update_buffer_data(
            ctx,
            blackboard,
            runtime_internal_variables,
            glam::vec2(w as f32, h as f32),
        );

        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("IsfScene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &self.get_output_texture_view(),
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

    fn get_output_texture_view(&self) -> wgpu::TextureView {
        self.output_texture
            .as_ref()
            .unwrap()
            .create_view(&Default::default()) // TODO shouldn't recreate the view all the time. The perf cost is small, but still
    }
}

impl Output {
    pub fn new(ctx: &WgpuContext) -> Self {
        let swapchain_capabilities = ctx.surface.get_capabilities(&ctx.adapter);
        let swapchain_format = swapchain_capabilities.formats[0];

        Output {
            swapchain_format,
            output_blitter: TextureBlitter::new(&ctx.device, swapchain_format),
        }
    }

    pub fn present(
        &mut self,
        ctx: &WgpuContext,
        preview_rect: &PreviewRect,
        output_texture_view: wgpu::TextureView,
    ) -> Option<()> {
        let frame = ctx.surface.get_current_texture().ok()?; // Exit as early as possible if no texture is available for rendering
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Output"),
            });

        self.output_blitter.blit(
            &ctx.device,
            &mut encoder,
            &output_texture_view,
            &frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default()),
            Some(preview_rect.0.clone()),
        );

        ctx.queue.submit([encoder.finish()]);
        frame.present();
        Some(())
    }
}
