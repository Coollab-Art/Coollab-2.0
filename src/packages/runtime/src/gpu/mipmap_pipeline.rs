use crate::gpu::bilinear_filter::{FilterOutside, bilinear_filter_wgsl};
use crate::gpu::cache_store::PooledTexture;
use crate::gpu::texel_conversion::{TexelConversion, texel_conversion_shader};
use crate::image_data::Outside;
use crate::prelude::FrameEncoder;
use utils::{ImageSize, Result};
use wgpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor,
    BindGroupLayoutEntry, BindingType, ColorTargetState, ColorWrites, Device, FragmentState,
    FrontFace, MultisampleState, PipelineCompilationOptions, PipelineLayout,
    PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology, RenderPipeline,
    RenderPipelineDescriptor, ShaderModule, ShaderStages, StoreOp, TextureFormat,
    TextureSampleType, TextureViewDimension, VertexState,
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

/// What every [`MipmapPipeline`] shares, built once per device: its bind
/// group layout - so the bind groups a texture keeps serve every format and
/// conversion it is mipmapped with - and its shader.
pub struct MipmapShader {
    bind_group_layout: BindGroupLayout,
    pipeline_layout: PipelineLayout,
    shader: ShaderModule,
}

impl MipmapShader {
    pub fn new(device: &Device) -> Result<Self> {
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

        let clamped = FilterOutside::Fixed(Outside::Clamp);
        let filtered_source = bilinear_filter_wgsl("source_texture", "uv", "0", clamped, |texel| {
            format!("converted({texel}, PER_TEXEL_STEPS, NO_TEXEL_PARAMS)")
        });
        let source = format!(
            "{}fn filtered_source(uv: vec2<f32>) -> vec4<f32> {{\n{filtered_source}    return filtered;\n}}\n",
            include_str!("mipmap.wgsl")
        );
        let shader = texel_conversion_shader(device, "mipmap.wgsl", &source)?;
        Ok(Self {
            bind_group_layout,
            pipeline_layout,
            shader,
        })
    }
}

/// Generates a texture's mipmaps for one format, each level filtered as its
/// conversion says. See
/// `24-Mipmap Generation and LOD Bias.md` and `240-Mipmaps Where Read.md`.
pub struct MipmapPipeline {
    pipeline: RenderPipeline,
    bind_group_layout: BindGroupLayout,
}

impl MipmapPipeline {
    pub fn new(
        device: &Device,
        shared: &MipmapShader,
        format: TextureFormat,
        conversion: TexelConversion,
    ) -> Self {
        let [per_texel_steps, after_filtering_steps] = conversion.flags();
        let pipeline = device.create_render_pipeline(&RenderPipelineDescriptor {
            label: Some("MipmapPipeline::pipeline"),
            layout: Some(&shared.pipeline_layout),
            vertex: VertexState {
                module: &shared.shader,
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
                module: &shared.shader,
                entry_point: Some("fs_main"),
                compilation_options: PipelineCompilationOptions {
                    constants: &[
                        ("PER_TEXEL_STEPS", f64::from(per_texel_steps)),
                        ("AFTER_FILTERING_STEPS", f64::from(after_filtering_steps)),
                    ],
                    ..PipelineCompilationOptions::default()
                },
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
            bind_group_layout: shared.bind_group_layout.clone(),
        }
    }

    pub(crate) fn bind_group_layout(&self) -> &BindGroupLayout {
        &self.bind_group_layout
    }

    /// Binds `source_view`, a single level, to be read into the next one.
    pub(crate) fn bind_group(&self, device: &Device, source_view: &wgpu::TextureView) -> BindGroup {
        device.create_bind_group(&BindGroupDescriptor {
            label: Some("MipmapPipeline::bind_group"),
            layout: &self.bind_group_layout,
            entries: &[BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(source_view),
            }],
        })
    }

    /// No-op for textures with a single mip level. Each level's pass is
    /// timed when the frame is.
    pub fn generate(&self, device: &Device, frame: &mut FrameEncoder, texture: &PooledTexture) {
        let bind_groups = texture.mipmap_bind_groups(device, self);
        for (bind_group, destination_view) in bind_groups.iter().zip(texture.higher_level_views()) {
            let mut render_pass = frame.begin_render_pass(
                Some("MipmapPipeline"),
                &[Some(wgpu::RenderPassColorAttachment {
                    view: destination_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: StoreOp::Store,
                    },
                })],
                None,
            );

            render_pass.set_pipeline(&self.pipeline);
            render_pass.set_bind_group(0, bind_group, &[]);
            render_pass.draw(0..3, 0..1);
        }
    }
}
