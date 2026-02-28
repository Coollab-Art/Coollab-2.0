use crate::gpu::texture_pool::{PooledTexture, TexturePool, TextureSpec};
use crate::prelude::*;
use image::GenericImageView;

/// Always cheap to copy, uses Arc or similar mechanisms internally
#[derive(Clone, Debug)]
pub enum RuntimeData {
    Image(ImageData), // TODO specify color space
    UniformBuffer(UniformBufferData),
    // GpuTexture1d(GpuTexture1d), // TODO specify color space
                      // GpuBuffer,
    // CpuBuffer,
}

#[derive(Clone, Debug)]
pub struct UniformBufferData {
    pub buffer: wgpu::Buffer,
}

/// A node's output paired with its version number.
/// Used both for per-frame node_outputs and persistent node_caches.
#[derive(Clone, Debug)]
pub struct NodeOutput {
    pub data: RuntimeData,
    pub version: u64,
}

/// Whether this data might be modified in the future.
/// Used e.g. by Feedback nodes to decide whether to hold or blit.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DataOwnership {
    /// This data has already been produced and will/should never be modified again. It's safe to keep that handle and read from it at any time
    WontChange,
    /// This data might be modified again on the next frame. If you want to read from it on the next frame, you should make a deep copy
    MightChange,
}

#[derive(Clone, Debug)]
pub struct ImageData {
    pub cpu: Option<CpuImage>,
    pub gpu: Option<PooledTexture>,
    pub ownership: DataOwnership,
}

#[derive(Clone)]
pub struct CpuImage(pub Arc<image::DynamicImage>);

impl std::fmt::Debug for CpuImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("CpuImage")
            .field(&format_args!("{}x{}", self.0.width(), self.0.height()))
            .finish()
    }
}
// pub struct GpuTexture1d(wgpu::Texture);

impl ImageData {
    pub fn from_cpu(image: CpuImage, ownership: DataOwnership) -> Self {
        Self {
            cpu: Some(image),
            gpu: None,
            ownership,
        }
    }

    pub fn from_gpu(texture: PooledTexture, ownership: DataOwnership) -> Self {
        Self {
            cpu: None,
            gpu: Some(texture),
            ownership,
        }
    }

    // TODO should also have a struct to specify the format of the texture2d we want (color space, bit depth, etc.)
    /// Returns the GPU texture, converting from CPU if necessary.
    /// The result is cached so subsequent calls are free.
    pub fn as_gpu_texture(
        &mut self,
        wgpu: &WgpuContext,
        texture_pool: &mut TexturePool,
    ) -> &PooledTexture {
        if self.gpu.is_none() {
            let cpu = self
                .cpu
                .as_ref()
                .expect("ImageData has neither cpu nor gpu");
            self.gpu = Some(convert_cpu_image_to_gpu(wgpu, texture_pool, cpu));
        }
        self.gpu.as_ref().unwrap()
    }
}

fn convert_cpu_image_to_gpu(
    wgpu: &WgpuContext,
    texture_pool: &mut TexturePool,
    img: &CpuImage,
) -> PooledTexture {
    let img: &image::DynamicImage = img.0.as_ref();
    let img_rgba = img.to_rgba8(); // TODO we could avoid the copy if it's already in the right format
    let size: ImageSize = img.dimensions().into();
    let texture = texture_pool.acquire(
        &wgpu.device,
        &TextureSpec {
            size,
            format: wgpu::TextureFormat::Rgba8UnormSrgb, // TODO sometimes it's not sRGB, maybe we can check the color profile of the dynamic image to know that
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        },
    );
    wgpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &img_rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * size.width),
            rows_per_image: Some(size.height),
        },
        wgpu::Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: 1,
        },
    );

    texture
}
