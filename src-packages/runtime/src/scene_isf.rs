use crate::{
    UniformSourceDesc,
    bind_group::BindGroupData,
    fullscreen_pipeline::{FullscreenPipeline, FullscreenPipelineDesc},
    scene::Scene,
    variables::{self, Blackboard, Variable},
    wgpu_context::WgpuContext,
};

// ----------------
// Desc
// ----------------

pub struct IsfSceneDesc<'a> {
    pub fullscreen_pipeline: FullscreenPipelineDesc<'a>,
    // TODO list passes:
    // internal_render_targets: HashMap<String, wgpu::Texture>,
}

// ----------------
// Runtime
// ----------------

pub struct IsfScene {
    fullscreen_pipeline: FullscreenPipeline,
    internal_variables: Blackboard, // TODO we shouldn't use the Variable type because we don't care about metadata, only data
    output_texture: Option<wgpu::Texture>,
}

impl IsfScene {
    pub fn new(ctx: &WgpuContext, desc: &IsfSceneDesc) -> Option<Self> {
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
            &desc.fullscreen_pipeline,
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
                    load: wgpu::LoadOp::Clear(wgpu::Color {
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
