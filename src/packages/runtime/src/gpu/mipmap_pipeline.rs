use crate::op_profiler::PassTimestamps;
use crate::prelude::FrameEncoder;
use utils::ImageSize;
use wgpu::{
    BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, ColorTargetState, ColorWrites, Device,
    FragmentState, FrontFace, MultisampleState, PipelineCompilationOptions,
    PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology, RenderPassDescriptor,
    RenderPipeline, RenderPipelineDescriptor, ShaderStages, StoreOp, TextureFormat,
    TextureSampleType, TextureViewDescriptor, TextureViewDimension, VertexState, include_wgsl,
};

/// How many mip levels a texture of `size` has down to 1x1.
pub fn max_mip_levels(size: ImageSize) -> u32 {
    wgpu::Extent3d {
        width: size.width(),
        height: size.height(),
        depth_or_array_layers: 1,
    }
    .max_mips(wgpu::TextureDimension::D2)
}

/// A view of the single mip `level` of `texture`: what a render attachment
/// or a storage binding addresses.
pub fn mip_view(texture: &wgpu::Texture, level: u32) -> wgpu::TextureView {
    texture.create_view(&TextureViewDescriptor {
        base_mip_level: level,
        mip_level_count: Some(1),
        ..Default::default()
    })
}

// TODO(GPU) Since ISF sampling reads mip 0 only
// (`132-Texture Sampling and VVISF Parity.md`), mips are consumed solely by the blit's minification and by 3D
// mipmapped bindings - yet they are regenerated after every write. Worth
// profiling whether ISF-only chains should allocate single-mip textures instead.
/// Generates a texture's mipmaps for one format. See
/// `24-Mipmap Generation and LOD Bias.md`.
pub struct MipmapPipeline {
    pipeline: RenderPipeline,
    bind_group_layout: BindGroupLayout,
}

impl MipmapPipeline {
    pub fn new(device: &Device, format: TextureFormat) -> Self {
        let bind_group_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("MipmapPipeline::bind_group_layout"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::FRAGMENT,
                ty: BindingType::Texture {
                    // The shader uses `textureLoad`, which doesn't require a
                    // filterable texture.
                    sample_type: TextureSampleType::Float { filterable: false },
                    view_dimension: TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
            label: Some("MipmapPipeline::pipeline_layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let shader = device.create_shader_module(include_wgsl!("mipmap.wgsl"));
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("MipmapPipeline::pipeline"),
            layout: Some(&pipeline_layout),
            vertex: VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: PrimitiveState {
                topology: PrimitiveTopology::TriangleList,
                front_face: FrontFace::Ccw,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: MultisampleState::default(),
            fragment: Some(FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions::default(),
                targets: &[Some(ColorTargetState {
                    format,
                    blend: None,
                    write_mask: ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        Self {
            pipeline,
            bind_group_layout,
        }
    }

    /// No-op for textures with a single mip level. Each level's pass is
    /// timed when the frame is.
    pub fn generate(&self, device: &Device, frame: &mut FrameEncoder, texture: &wgpu::Texture) {
        for level in 1..texture.mip_level_count() {
            let source_view = mip_view(texture, level - 1);
            let destination_view = mip_view(texture, level);

            let bind_group = device.create_bind_group(&BindGroupDescriptor {
                label: Some("MipmapPipeline::bind_group"),
                layout: &self.bind_group_layout,
                entries: &[BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&source_view),
                }],
            });

            let timestamps = frame.pass_timestamps();
            let mut render_pass = frame.encoder().begin_render_pass(&RenderPassDescriptor {
                label: Some("MipmapPipeline"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &destination_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: timestamps.as_ref().map(PassTimestamps::render),
                occlusion_query_set: None,
                multiview_mask: None,
            });

            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, &bind_group, &[]);
            render_pass.draw(0..3, 0..1);
        }
    }
}
