use crate::gpu::texture_pool::TextureSpec;
use crate::image_data::{ColorSpace, ImageData};
use crate::prelude::*;
use wgpu::util::DeviceExt;

// TODO(Text) Phase 2: delete this op - its manual wgpu work (pipeline, buffers,
// render pass) should be expressed as graph nodes (`DtnRenderPipeline`,
// `DtnRenderPass`, dynamic vertex/index buffers) via a `DtnRenderText`
// composite in `compiler`.

#[repr(C)]
#[derive(Copy, Clone, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct TextVertex {
    position: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

impl TextVertex {
    fn desc() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<TextVertex>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &[
                wgpu::VertexAttribute {
                    offset: 0,
                    shader_location: 0,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 8,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: 16,
                    shader_location: 2,
                    format: wgpu::VertexFormat::Float32x4,
                },
            ],
        }
    }
}

#[derive(Debug, Clone)]
pub struct OpRenderTextDesc {
    pub label: Option<String>,
    pub layout: InputPin<DtyTextLayout>,
    pub atlas: InputPin<DtyGlyphAtlas>,
    /// The canvas size the text is centered in. Fed by `DtnRenderSize` (an op
    /// never reads the render size ambiently).
    pub render_size: InputPin<DtyImageSize>,
}

impl OpRenderTextDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.layout.from, self.atlas.from, self.render_size.from]
    }
}

pub struct OpRenderText {
    desc: OpRenderTextDesc,
    pipeline: Option<wgpu::RenderPipeline>,
    bind_group_layout: Option<wgpu::BindGroupLayout>,
    sampler: Option<wgpu::Sampler>,
}

impl std::fmt::Debug for OpRenderText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpRenderText").field("desc", &self.desc).finish()
    }
}

impl OpRenderText {
    pub fn new(desc: &OpRenderTextDesc) -> Self {
        Self {
            desc: desc.clone(),
            pipeline: None,
            bind_group_layout: None,
            sampler: None,
        }
    }

    fn create_gpu_resources(&mut self, wgpu_context: &WgpuContext) -> Result<()> {
        let device = &wgpu_context.device;
        wgpu_context.catch_errors("create text render pipeline", || {
            let shader = device.create_shader_module(wgpu::include_wgsl!("render_text.wgsl"));

            let bind_group_layout =
                device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("OpRenderText BindGroupLayout"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                });

            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("OpRenderText PipelineLayout"),
                bind_group_layouts: &[Some(&bind_group_layout)],
                immediate_size: 0,
            });

            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("OpRenderText Pipeline"),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: &[TextVertex::desc()],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8UnormSrgb,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });

            let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("OpRenderText Sampler"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                address_mode_w: wgpu::AddressMode::ClampToEdge,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            });

            self.pipeline = Some(pipeline);
            self.bind_group_layout = Some(bind_group_layout);
            self.sampler = Some(sampler);
        })
    }
}

impl Operation for OpRenderText {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("Render Text")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Vec<Data>> {
        let layout = ctx.resolve_text_layout(self.desc.layout.from)?;
        let atlas = ctx.resolve_glyph_atlas(self.desc.atlas.from)?;
        let render_size = ctx.resolve_image_size(&self.desc.render_size, "render_size")?;

        let atlas_gpu = atlas.image.as_gpu_texture(&mut ctx.texture_context())?;

        if self.pipeline.is_none() {
            self.create_gpu_resources(ctx.wgpu)?;
        }
        let (Some(pipeline), Some(bind_group_layout), Some(sampler)) =
            (&self.pipeline, &self.bind_group_layout, &self.sampler)
        else {
            return Err("Render-Text: GPU resources were not created".into());
        };

        // --- Compute pixel-space rectangles ---
        // Using glyphon's formula: x = physical_x + placement.left,
        //                          y = line_y + physical_y - placement.top
        struct GlyphRect {
            corners: [(f32, f32); 4],
            uv: [f32; 4],
            color: [f32; 4],
        }
        let mut rects = Vec::with_capacity(layout.glyphs.len());
        for glyph in &layout.glyphs {
            let Some(info) = atlas.glyph_infos.get(&glyph.cache_key) else {
                continue;
            };
            let gx = glyph.physical_x + info.left as f32;
            let gy = glyph.line_y + glyph.physical_y - info.top as f32;
            let w = info.width as f32;
            let h = info.height as f32;
            if w <= 0.0 || h <= 0.0 {
                continue;
            }

            // Per-glyph scale, then rotation, about the glyph's own center,
            // then translation - all baked into the vertex positions.
            let cx = gx + w / 2.0;
            let cy = gy + h / 2.0;
            let cos_r = glyph.rotation.cos();
            let sin_r = glyph.rotation.sin();
            let transform_point = |px: f32, py: f32| -> (f32, f32) {
                let sx = (px - cx) * glyph.scale[0];
                let sy = (py - cy) * glyph.scale[1];
                let rx = sx * cos_r - sy * sin_r;
                let ry = sx * sin_r + sy * cos_r;
                (rx + cx + glyph.translation[0], ry + cy + glyph.translation[1])
            };
            let top_left = transform_point(gx, gy);
            let top_right = transform_point(gx + w, gy);
            let bottom_right = transform_point(gx + w, gy + h);
            let bottom_left = transform_point(gx, gy + h);

            // The span color cosmic-text attached (if any), tinted by the
            // RichChar color (which the animations multiply into).
            let base_color = match glyph.color_opt {
                Some(c) => [
                    c.r() as f32 / 255.0,
                    c.g() as f32 / 255.0,
                    c.b() as f32 / 255.0,
                    c.a() as f32 / 255.0,
                ],
                None => [1.0, 1.0, 1.0, 1.0],
            };
            rects.push(GlyphRect {
                corners: [top_left, top_right, bottom_right, bottom_left],
                uv: info.uv,
                color: [
                    base_color[0] * glyph.color[0],
                    base_color[1] * glyph.color[1],
                    base_color[2] * glyph.color[2],
                    base_color[3] * glyph.color[3],
                ],
            });
        }

        let canvas_w = render_size.width().max(1) as f32;
        let canvas_h = render_size.height().max(1) as f32;

        let target_texture = ctx.texture_pool.acquire(
            &ctx.wgpu.device,
            &TextureSpec {
                size: render_size,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                mip_level_count: 1,
            },
        );

        // --- Build vertex/index buffers, normalizing into [-1, 1] clip space ---
        let mut vertices: Vec<TextVertex> = Vec::new();
        let mut indices: Vec<u16> = Vec::new();

        // Center the text layout within the canvas.
        let offset_x = (canvas_w - layout.size[0]) / 2.0;
        let offset_y = (canvas_h - layout.size[1]) / 2.0;
        for rect in &rects {
            let map_x = |px: f32| -> f32 { ((px + offset_x) / canvas_w) * 2.0 - 1.0 };
            // Y is flipped in clip space (top = +1, bottom = -1).
            let map_y = |py: f32| -> f32 { 1.0 - ((py + offset_y) / canvas_h) * 2.0 };

            let base_index = vertices.len() as u16;
            // Quad corners in [top-left, top-right, bottom-right, bottom-left]
            // order; uv is [u0, v0, u1, v1].
            for (corner, uv) in [
                (rect.corners[0], [rect.uv[0], rect.uv[1]]),
                (rect.corners[3], [rect.uv[0], rect.uv[3]]),
                (rect.corners[2], [rect.uv[2], rect.uv[3]]),
                (rect.corners[1], [rect.uv[2], rect.uv[1]]),
            ] {
                vertices.push(TextVertex {
                    position: [map_x(corner.0), map_y(corner.1)],
                    uv,
                    color: rect.color,
                });
            }
            indices.extend_from_slice(&[
                base_index,
                base_index + 1,
                base_index + 2,
                base_index,
                base_index + 2,
                base_index + 3,
            ]);
        }

        let device = &ctx.wgpu.device;
        let draw_resources = if indices.is_empty() {
            None
        } else {
            let vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("OpRenderText Vertex Buffer"),
                contents: bytemuck::cast_slice(&vertices),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("OpRenderText Index Buffer"),
                contents: bytemuck::cast_slice(&indices),
                usage: wgpu::BufferUsages::INDEX,
            });
            let atlas_view = atlas_gpu.create_view(&wgpu::TextureViewDescriptor::default());
            let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("OpRenderText BindGroup"),
                layout: bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&atlas_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            });
            Some((vertex_buffer, index_buffer, bind_group))
        };

        let encoder = ctx
            .encoder
            .as_mut()
            .ok_or("GPU node executed without an encoder (runtime bug)")?;

        // The pass always runs, so the target is cleared even when there is no
        // visible glyph (a pool texture holds whatever the previous user left).
        let view = target_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("RenderText Pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                depth_slice: None,
                view: &view,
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
            multiview_mask: None,
        });

        if let Some((vertex_buffer, index_buffer, bind_group)) = &draw_resources {
            render_pass.set_pipeline(pipeline);
            render_pass.set_bind_group(0, bind_group, &[]);
            render_pass.set_vertex_buffer(0, vertex_buffer.slice(..));
            render_pass.set_index_buffer(index_buffer.slice(..), wgpu::IndexFormat::Uint16);
            render_pass.draw_indexed(0..indices.len() as u32, 0, 0..1);
        }
        drop(render_pass);

        Ok(vec![Data::Image(ImageData::from_gpu(
            target_texture,
            ColorSpace::LinearRgb,
        ))])
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
