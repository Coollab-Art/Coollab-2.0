use crate::gpu::texture_pool::PooledTexture;
use crate::prelude::*;
use image::GenericImageView;

/// Always cheap to copy, uses Arc or similar mechanisms internally
pub enum RuntimeData {
    GpuTexture2d(GpuTexture2d), // TODO specify color space
    CpuImage(CpuImage),         // TODO specify color space
                                // GpuTexture1d(GpuTexture1d), // TODO specify color space
                                // GpuBuffer,
                                // CpuBuffer,
}

/// Distinguishes transient textures (safe to claim) from persistent ones (must copy).
/// Used e.g. by Feedback nodes to decide whether to hold or blit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TextureOwnership {
    /// This texture has already been rendered to and will/should never be modified again. It's safe to keep that handle and read from it at any time
    Transient,
    /// This texture might be modified again on the next frame. If you want to read from it on the next frame, you should make a deep copy to a new texture
    Persistent,
}

#[derive(Clone)]
pub struct GpuTexture2d {
    pub texture: PooledTexture,
    pub ownership: TextureOwnership,
}

pub struct CpuImage(pub Arc<image::DynamicImage>);
// pub struct GpuTexture1d(wgpu::Texture);

impl RuntimeData {
    pub fn convert_to_gpu_texture_2d(&self, ctx: &WgpuContext) -> GpuTexture2d {
        // TODO should also have a struct to specify the format of the texture2d we want (color space, bit depth, etc.)
        match &self {
            RuntimeData::GpuTexture2d(gpu_tex_2d) => gpu_tex_2d.clone(),
            RuntimeData::CpuImage(data) => convert_cpu_image_to_gpu_texture_2d(ctx, data),
            _ => panic!("Cannot convert to Texture2D"), // TODO better error handling
        }
    }
}

fn convert_cpu_image_to_gpu_texture_2d(ctx: &WgpuContext, img: &CpuImage) -> GpuTexture2d {
    let img: &image::DynamicImage = img.0.as_ref();
    let img_rgba = img.to_rgba8(); // TODO we could avoid the copy if it's already in the right format
    let img_dimensions = img.dimensions();
    let texture_size = wgpu::Extent3d {
        width: img_dimensions.0,
        height: img_dimensions.1,
        depth_or_array_layers: 1,
    };
    let texture = ctx.device.create_texture(&wgpu::TextureDescriptor {
        size: texture_size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb, // TODO sometimes it's not sRGB, maybe we can check the color profile of the dynamic image to know that
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        label: Some("diffuse_texture"), // TODO
        view_formats: &[],
    });
    ctx.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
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

    GpuTexture2d {
        texture: PooledTexture::new(texture),
        ownership: TextureOwnership::Transient,
    }
}
