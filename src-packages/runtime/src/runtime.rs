use crate::fullscreen_pipeline::*;
use crate::runtime_desc::*;
use crate::texture_blitter::TextureBlitter;
use crate::variables;
use crate::variables::{blackboard::Blackboard, variable::Variable};
use crate::wgpu_context::WgpuContext;
use wgpu::{Color, TextureViewDescriptor};

#[derive(Debug, Default)]
pub struct PreviewRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub struct SceneInstance {
    fullscreen_pipeline: FullscreenPipeline,
    last_render_time: f32,
    internal_variables: Blackboard, // TODO we shouldn't use the Variable type because we don't care about metadata, only data
}

// TODO should be renamed PreviewOutput? Or WindowOutput?
pub struct Output {
    output_texture: Option<wgpu::Texture>,
    pub swapchain_format: wgpu::TextureFormat,
    output_blitter: TextureBlitter,
}

impl SceneInstance {
    pub fn new(
        ctx: &WgpuContext,
        graph: &RuntimeGraphDesc, // TODO should be called Scene
        texture_format: wgpu::TextureFormat,
    ) -> Option<Self> {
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
            FullscreenPipeline::new(ctx, &texture_format, &graph.fullscreen_pipeline)?; // TODO should the swapchain_format be part of the ctx?

        Some(SceneInstance {
            fullscreen_pipeline,
            last_render_time: 0.0,
            internal_variables,
        })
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

    pub fn render(
        &mut self,
        texture: &wgpu::Texture,
        encoder: &mut wgpu::CommandEncoder,
        ctx: &WgpuContext,
        blackboard: &Blackboard,
    ) {
        self.update_buffer_data(
            ctx,
            blackboard,
            glam::vec2(texture.width() as f32, texture.height() as f32),
        );

        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &texture.create_view(&wgpu::TextureViewDescriptor::default()),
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

    fn update_buffer_data(
        &mut self,
        ctx: &WgpuContext,
        blackboard: &Blackboard,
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
                            UniformSourceDesc::InternalVariable { id } => {
                                self.internal_variables.get(id)?.content.as_bytes()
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
}

impl Output {
    pub fn new(ctx: &WgpuContext) -> Self {
        let swapchain_capabilities = ctx.surface.get_capabilities(&ctx.adapter);
        let swapchain_format = swapchain_capabilities.formats[0];

        Output {
            output_texture: None,
            swapchain_format,
            output_blitter: TextureBlitter::new(&ctx.device, swapchain_format),
        }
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
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        }));
    }

    pub fn render(
        &mut self,
        ctx: &WgpuContext,
        blackboard: &Blackboard,
        preview_rect: &PreviewRect,
        scene_instance: &mut SceneInstance,
    ) -> Option<()> {
        let frame = ctx.surface.get_current_texture().ok()?; // Exit as early as possible if no texture is available for rendering
        self.update_output_texture_ifn(ctx, preview_rect.w as u32, preview_rect.h as u32);
        let mut encoder = ctx
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });

        let output_texture = self.output_texture.as_ref().unwrap(); // unwrap() is safe because update_output_texture_ifn() ensures the texture is created
        scene_instance.render(output_texture, &mut encoder, ctx, blackboard);

        self.output_blitter.copy(
            &ctx.device,
            &mut encoder,
            &output_texture.create_view(&wgpu::TextureViewDescriptor::default()),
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
