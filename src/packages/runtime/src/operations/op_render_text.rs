use crate::prelude::*;
use wgpu::util::DeviceExt;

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
                    offset: std::mem::size_of::<[f32; 2]>() as wgpu::BufferAddress,
                    shader_location: 1,
                    format: wgpu::VertexFormat::Float32x2,
                },
                wgpu::VertexAttribute {
                    offset: std::mem::size_of::<[f32; 4]>() as wgpu::BufferAddress,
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
    pub layout: InputPin<crate::prelude::Data>,
    pub atlas: InputPin<crate::prelude::Data>,
}

impl OpRenderTextDesc {
    pub fn inputs(&self) -> Vec<OutputPinRef> {
        vec![self.layout.from, self.atlas.from]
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
        f.debug_struct("OpRenderText")
            .field("desc", &self.desc)
            .finish()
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
}

impl Operation for OpRenderText {
    fn label(&self) -> &str {
        self.desc.label.as_deref().unwrap_or("RenderText")
    }

    fn execute(&mut self, ctx: &mut GpuContext) -> Result<Data> {
        let layout_data = ctx.resolve_data(self.desc.layout.from)?;
        let atlas_data = ctx.resolve_data(self.desc.atlas.from)?;

        let layout = match layout_data {
            Data::TextLayout(l) => l,
            _ => return Err("OpRenderText: Expected TextLayout input".into()),
        };
        let atlas = match atlas_data {
            Data::GlyphAtlas(a) => a,
            _ => return Err("OpRenderText: Expected GlyphAtlas input".into()),
        };

        // For simplicity, we just use the TextureBlitter to draw each glyph quad as a separate blit for now.
        // It's not perfectly optimized (a single instanced draw call would be better), 
        // but it fits seamlessly into Coollab's existing GPU infrastructure and avoids creating a custom pipeline.
        
        // Ensure atlas is on GPU
        let atlas_gpu = atlas.image.as_gpu_texture(&mut ctx.texture_context())?;

        // Initialize pipeline if needed
        if self.pipeline.is_none() {
            let device = &ctx.texture_context().wgpu.device;

            let shader = device.create_shader_module(wgpu::include_wgsl!("render_text.wgsl"));

            let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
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
        }

        // --- Pass 1: compute pixel-space rectangles and bounding box ---
        // Using glyphon's formula: x = physical_x + placement.left,
        //                          y = line_y + physical_y - placement.top
        struct GlyphRect {
            corners: [(f32, f32); 4],
            uv: [f32; 4],
            color: [f32; 4],
        }
        let mut rects = Vec::with_capacity(layout.glyphs.len());
        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;

        for glyph in &layout.glyphs {
            let Some(info) = atlas.glyph_infos.get(&glyph.cache_key) else { continue };

            let gx = glyph.physical_x + info.left as f32;
            let gy = glyph.line_y + glyph.physical_y - info.top as f32;
            let w = info.width as f32;
            let h = info.height as f32;

            if w <= 0.0 || h <= 0.0 { continue; }

            let cx = gx + w / 2.0;
            let cy = gy + h / 2.0;
            let cos_r = glyph.rotation.cos();
            let sin_r = glyph.rotation.sin();

            let transform_point = |px: f32, py: f32| -> (f32, f32) {
                // Scale around center
                let sx = (px - cx) * glyph.scale[0];
                let sy = (py - cy) * glyph.scale[1];
                // Rotate around center
                let rx = sx * cos_r - sy * sin_r;
                let ry = sx * sin_r + sy * cos_r;
                // Translate & un-translate center
                (rx + cx + glyph.translation[0], ry + cy + glyph.translation[1])
            };

            let p0 = transform_point(gx, gy); // top-left
            let p1 = transform_point(gx + w, gy); // top-right
            let p2 = transform_point(gx + w, gy + h); // bottom-right
            let p3 = transform_point(gx, gy + h); // bottom-left

            min_x = min_x.min(p0.0).min(p1.0).min(p2.0).min(p3.0);
            min_y = min_y.min(p0.1).min(p1.1).min(p2.1).min(p3.1);
            max_x = max_x.max(p0.0).max(p1.0).max(p2.0).max(p3.0);
            max_y = max_y.max(p0.1).max(p1.1).max(p2.1).max(p3.1);

            let base_color = match glyph.color_opt {
                Some(c) => [c.r() as f32 / 255.0, c.g() as f32 / 255.0, c.b() as f32 / 255.0, c.a() as f32 / 255.0],
                None => [1.0, 1.0, 1.0, 1.0],
            };
            let color = [
                base_color[0] * glyph.color[0],
                base_color[1] * glyph.color[1],
                base_color[2] * glyph.color[2],
                base_color[3] * glyph.color[3],
            ];
            rects.push(GlyphRect { corners: [p0, p1, p2, p3], uv: info.uv, color });
        }

        if rects.is_empty() {
            // No visible glyphs — return a 1×1 transparent texture.
            let texture_spec = crate::gpu::texture_pool::TextureSpec {
                size: ImageSize { width: 1, height: 1 },
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                mip_level_count: 1,
            };
            let tex = {
                let tex_ctx = ctx.texture_context();
                tex_ctx.texture_pool.acquire(&tex_ctx.wgpu.device, &texture_spec)
            };
            return Ok(Data::Image(ImageData::from_gpu(
                tex,
                crate::image_data::ColorSpace::LinearRgb,
                crate::prelude::DataOwnership::WontChange,
            )));
        }

        // --- Create the output texture sized to the actual glyph bounding box ---
        let bbox_w = (max_x - min_x).ceil().max(1.0);
        let bbox_h = (max_y - min_y).ceil().max(1.0);

        let texture_spec = crate::gpu::texture_pool::TextureSpec {
            size: ImageSize {
                width: bbox_w as u32,
                height: bbox_h as u32,
            },
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            mip_level_count: 1,
        };
        let target_texture = {
            let tex_ctx = ctx.texture_context();
            tex_ctx.texture_pool.acquire(&tex_ctx.wgpu.device, &texture_spec)
        };

        // --- Pass 2: build vertex/index buffers, normalizing into [-1, 1] clip space ---
        let mut vertices: Vec<TextVertex> = Vec::new();
        let mut indices: Vec<u16> = Vec::new();

        for rect in &rects {
            // Shift so min corner maps to 0, then normalize to [0,1], then to [-1,1].
            let map_x = |px: f32| -> f32 { ((px - min_x) / bbox_w) * 2.0 - 1.0 };
            // Y is flipped in clip space (top = +1, bottom = -1).
            let map_y = |py: f32| -> f32 { 1.0 - ((py - min_y) / bbox_h) * 2.0 };

            let base_index = vertices.len() as u16;

            // Top-left (p0)
            vertices.push(TextVertex {
                position: [map_x(rect.corners[0].0), map_y(rect.corners[0].1)],
                uv: [rect.uv[0], rect.uv[1]],
                color: rect.color,
            });
            // Bottom-left (p3)
            vertices.push(TextVertex {
                position: [map_x(rect.corners[3].0), map_y(rect.corners[3].1)],
                uv: [rect.uv[0], rect.uv[3]],
                color: rect.color,
            });
            // Bottom-right (p2)
            vertices.push(TextVertex {
                position: [map_x(rect.corners[2].0), map_y(rect.corners[2].1)],
                uv: [rect.uv[2], rect.uv[3]],
                color: rect.color,
            });
            // Top-right (p1)
            vertices.push(TextVertex {
                position: [map_x(rect.corners[1].0), map_y(rect.corners[1].1)],
                uv: [rect.uv[2], rect.uv[1]],
                color: rect.color,
            });

            indices.extend_from_slice(&[
                base_index, base_index + 1, base_index + 2,
                base_index, base_index + 2, base_index + 3,
            ]);
        }

        let device = &ctx.texture_context().wgpu.device;

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("RenderText Encoder"),
        });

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
            layout: self.bind_group_layout.as_ref().unwrap(),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(self.sampler.as_ref().unwrap()),
                },
            ],
        });

        {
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

            if !indices.is_empty() {
                render_pass.set_pipeline(self.pipeline.as_ref().unwrap());
                render_pass.set_bind_group(0, &bind_group, &[]);
                render_pass.set_vertex_buffer(0, vertex_buffer.slice(..));
                render_pass.set_index_buffer(index_buffer.slice(..), wgpu::IndexFormat::Uint16);
                render_pass.draw_indexed(0..indices.len() as u32, 0, 0..1);
            }
        }

        ctx.texture_context().wgpu.queue.submit(std::iter::once(encoder.finish()));

        Ok(Data::Image(crate::image_data::ImageData::from_gpu(
            target_texture,
            crate::image_data::ColorSpace::LinearRgb,
            crate::prelude::DataOwnership::WontChange,
        )))
    }

    fn kind(&self) -> OpKind {
        OpKind::Gpu
    }

    fn version(&self, ctx: &ResolveContext) -> Result<OpVersion> {
        ctx.version_from_inputs(&self.desc.inputs())
    }
}
