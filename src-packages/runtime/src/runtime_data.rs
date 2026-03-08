use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::{PooledTexture, TexturePool, TextureSpec, max_mip_levels};
use crate::prelude::*;
use image::GenericImageView;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorSpace {
    Srgb,
    LinearRgb,
}

impl ColorSpace {
    fn default_texture_format(self) -> wgpu::TextureFormat {
        match self {
            ColorSpace::Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
            ColorSpace::LinearRgb => wgpu::TextureFormat::Rgba8Unorm,
        }
    }
}

/// Always cheap to copy, uses Arc or similar mechanisms internally
#[derive(Clone, Debug)]
pub enum RuntimeData {
    Image(ImageData),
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

/// Image data with optional CPU and GPU representations.
/// GPU textures are cached per format via interior mutability — clones share the same cache,
/// so converting to GPU in one clone makes it available to all others.
/// See `docs/Dev/Design Decisions/2026-03-07 2-ImageData and ImageLibrary Refactoring.md`.
#[derive(Clone)]
pub struct ImageData {
    cpu: Option<CpuImage>,
    color_space: ColorSpace, // TODO should be attached to the cpu image, because we might have several instances of the cpu data, one for each color space
    gpu_cache: Arc<Mutex<Vec<PooledTexture>>>,
    pub ownership: DataOwnership,
}

impl std::fmt::Debug for ImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let gpu_formats: Vec<wgpu::TextureFormat> = self
            .gpu_cache
            .lock()
            .unwrap()
            .iter()
            .map(|t| t.format())
            .collect();
        f.debug_struct("ImageData")
            .field("cpu", &self.cpu)
            .field("color_space", &self.color_space)
            .field("gpu_formats", &gpu_formats)
            .field("ownership", &self.ownership)
            .finish()
    }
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
    pub fn from_cpu(image: CpuImage, color_space: ColorSpace, ownership: DataOwnership) -> Self {
        Self {
            cpu: Some(image),
            color_space,
            gpu_cache: Arc::new(Mutex::new(Vec::new())),
            ownership,
        }
    }

    pub fn from_gpu(
        texture: PooledTexture,
        color_space: ColorSpace,
        ownership: DataOwnership,
    ) -> Self {
        Self {
            cpu: None,
            color_space,
            gpu_cache: Arc::new(Mutex::new(vec![texture])),
            ownership,
        }
    }

    /// Returns the number of ImageData clones sharing this data.
    /// Used by ImageLibrary for eviction: if == 1, only the library holds it.
    pub fn ref_count(&self) -> usize {
        // We count via the gpu_cache Arc since it's always present (non-optional), and all Arcs in ImageData are cloned together so their counts stay in sync.
        Arc::strong_count(&self.gpu_cache)
    }
    // TODO should also have a struct to specify the format of the texture2d we want (color space, bit depth, etc.)
    /// Returns a GPU texture, converting from CPU if necessary.
    /// If a GPU texture is already cached (in any format), returns it directly.
    /// Otherwise converts from CPU using Rgba8UnormSrgb as default format.
    /// The result is cached — subsequent calls are free.
    /// Since the cache is shared across clones (via Arc<Mutex>), converting in one clone
    /// makes it available to all others.
    pub fn as_gpu_texture(
        &self,
        wgpu_context: &WgpuContext,
        texture_pool: &mut TexturePool,
        mipmap_generator: &mut MipmapGenerator,
    ) -> Result<PooledTexture> {
        let mut cache = self.gpu_cache.lock().unwrap();
        if let Some(texture) = cache.first().cloned() {
            return Ok(texture);
        }
        if let Some(cpu) = &self.cpu {
            let format = self.color_space.default_texture_format();
            let texture =
                convert_cpu_image_to_gpu(wgpu_context, texture_pool, mipmap_generator, cpu, format);
            cache.push(texture.clone());
            return Ok(texture);
        }
        debug_assert!(false, "ImageData has no data at all (neither cpu nor gpu)");
        Err("ImageData has no data at all (neither cpu nor gpu)".into())
    }

    /// Returns a GPU texture in the exact requested format
    /// Use this when the format matters (e.g. presenting to a surface, downloading pixel data)
    // TODO use this function when exporting an image (is it really necessary to specify a format? since we run a blit pass anyways) and when using in output (is it necessary to ensure the right format? since we run a blit pass anyways)
    pub fn as_gpu_texture_with_format(
        &self,
        wgpu_context: &WgpuContext,
        texture_pool: &mut TexturePool,
        mipmap_generator: &mut MipmapGenerator,
        format: wgpu::TextureFormat,
    ) -> Result<PooledTexture> {
        let mut cache = self.gpu_cache.lock().unwrap();
        if let Some(texture) = cache.iter().find(|t| t.format() == format) {
            return Ok(texture.clone());
        }
        if let Some(cpu) = &self.cpu {
            let texture =
                convert_cpu_image_to_gpu(wgpu_context, texture_pool, mipmap_generator, cpu, format);
            cache.push(texture.clone());
            return Ok(texture);
        }
        if let Some(texture) = cache.first().cloned() {
            // TODO proper GPU->GPU format conversion via a blit render pass
            todo!()
        }
        debug_assert!(false, "ImageData has no data at all (neither cpu nor gpu)");
        Err("ImageData has no data at all (neither cpu nor gpu)".into())
    }
}

fn convert_cpu_image_to_gpu(
    wgpu: &WgpuContext,
    texture_pool: &mut TexturePool,
    mipmap_generator: &mut MipmapGenerator,
    img: &CpuImage,
    format: wgpu::TextureFormat,
) -> PooledTexture {
    let img: &image::DynamicImage = img.0.as_ref();
    let size: ImageSize = img.dimensions().into();
    let (bytes, bytes_per_pixel) = convert_image_to_format(img, format);
    let mip_level_count = max_mip_levels(size);
    let texture = texture_pool.acquire(
        &wgpu.device,
        &TextureSpec {
            size,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT, // Needed for mipmap generation
            mip_level_count,
        },
    );
    wgpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        &bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(bytes_per_pixel * size.width),
            rows_per_image: Some(size.height),
        },
        wgpu::Extent3d {
            width: size.width,
            height: size.height,
            depth_or_array_layers: 1,
        },
    );

    // Generate mipmaps via a one-off command encoder.
    // This only runs when a CPU image is first uploaded to the GPU (then cached).
    if mip_level_count > 1 {
        let mut encoder = wgpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Mipmap generation (CPU upload)"),
            });
        mipmap_generator.generate(&wgpu.device, &mut encoder, &texture);
        wgpu.queue.submit([encoder.finish()]);
    }

    texture
}

/// Converts a DynamicImage to raw bytes in the requested GPU format.
/// Returns (bytes, bytes_per_pixel).
fn convert_image_to_format(
    img: &image::DynamicImage,
    format: wgpu::TextureFormat,
) -> (Vec<u8>, u32) {
    match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => {
            let rgba = img.to_rgba8(); // TODO we could avoid the copy if it's already in the right format
            (rgba.into_raw(), 4)
        }
        wgpu::TextureFormat::Rgba32Float => {
            let rgba = img.to_rgba32f();
            let bytes: Vec<u8> = rgba.as_raw().iter().flat_map(|f| f.to_le_bytes()).collect();
            (bytes, 16)
        }
        _ => panic!("Unsupported texture format for CPU->GPU conversion: {format:?}"),
    }
}
