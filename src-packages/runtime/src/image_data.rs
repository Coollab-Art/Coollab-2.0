use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_blitter::TextureBlitter;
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

/// Image data with optional CPU and GPU representations.
/// GPU textures are cached per format via interior mutability — clones share the same cache,
/// so converting to GPU in one clone makes it available to all others.
/// See `2026-03-07 2-ImageData and ImageLibrary Refactoring.md`.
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

    /// Returns an RGBA8 image, downloading from GPU if necessary.
    /// If CPU data exists, converts directly. If only GPU data exists,
    /// blits to a staging texture, copies to a buffer, maps it, and reads back the pixels.
    pub fn to_cpu_image_rgba8(
        &self,
        wgpu_context: &WgpuContext,
        texture_pool: &mut TexturePool,
        mipmap_generator: &mut MipmapGenerator,
    ) -> Result<image::RgbaImage> {
        // Fast path: if we have CPU data, convert directly without touching the GPU
        if let Some(cpu) = &self.cpu {
            return Ok(cpu.0.to_rgba8());
        }

        // Slow path: download from GPU
        let gpu_texture = self.as_gpu_texture(wgpu_context, texture_pool, mipmap_generator)?; // TODO we can probably query a specific format, and then download_gpu_texture would expect that specific format and not need to convert (but might still need to copy to a texture that has COPY_SRC flag, or we always add COPY_SRC to all textures if it doesn't have much of a cost (though we are trading runtime perf for speed of export which might not be a smart tradeoff))
        let pixels = download_gpu_texture(wgpu_context, texture_pool, &gpu_texture)?;
        image::RgbaImage::from_raw(gpu_texture.width(), gpu_texture.height(), pixels)
            .ok_or_else(|| "Failed to create RgbaImage from downloaded GPU pixels".into())
    }
}

/// Download RGBA8 pixels from a GPU texture.
/// Blits to a Rgba8Unorm staging texture, copies to a CPU-readable buffer,
/// maps it, and returns the raw pixel bytes (row padding stripped).
fn download_gpu_texture(
    ctx: &WgpuContext,
    texture_pool: &mut TexturePool,
    texture: &wgpu::Texture,
) -> Result<Vec<u8>> {
    let width = texture.width();
    let height = texture.height();

    // Copy to our texture to make sure it's in the right format
    let staging_texture = texture_pool.acquire(
        &ctx.device,
        &TextureSpec {
            size: ImageSize { width, height },
            format: wgpu::TextureFormat::Rgba8Unorm, // Rgba8Unorm round-trips 8-bit values perfectly and is compatible with the TextureBlitter (which outputs vec4<f32>). Rgba8Uint would require a separate blit shader for no precision benefit.
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            mip_level_count: 1,
        },
    );

    let blitter = TextureBlitter::new(&ctx.device, wgpu::TextureFormat::Rgba8Unorm); // TODO shouldn't recreate the Blitter all the time, the Runtime should have a cache of blitters for all formats
    let mut encoder = ctx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("download_gpu_texture"),
        });
    blitter.blit(
        &ctx.device,
        &mut encoder,
        &texture.create_view(&Default::default()),
        &staging_texture.create_view(&Default::default()),
        None,
    );

    // Copy to the buffer to get the pixels on the CPU
    let bytes_per_pixel = 4u32;
    let unpadded_bytes_per_row = width * bytes_per_pixel;
    let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(256) * 256;
    let buffer_size = padded_bytes_per_row as u64 * height as u64;

    let buffer = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("download_gpu_texture buffer"),
        size: buffer_size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });

    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &staging_texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bytes_per_row),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );

    ctx.queue.submit([encoder.finish()]);

    let buffer_slice = buffer.slice(..);
    let (sender, receiver) = std::sync::mpsc::channel();
    buffer_slice.map_async(wgpu::MapMode::Read, move |result| {
        let _ = sender.send(result);
    });

    // TODO Wait for the GPU to finish working on the submitted work. This doesn't work on WebGPU, so we would need
    // to rely on the callback to know when the buffer is mapped. (Or maybe we just disable exporting images in the Web version?
    ctx.device
        .poll(wgpu::PollType::wait_indefinitely())
        .map_err(|e| format!("GPU poll failed while downloading texture: {e}"))?;

    receiver
        .recv()
        .map_err(|e| format!("Failed to receive map_async result: {e}"))?
        .map_err(|e| format!("Buffer mapping failed: {e}"))?;

    let data = buffer_slice.get_mapped_range();
    // Remove padding
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for chunk in data.chunks(padded_bytes_per_row as usize) {
        pixels.extend_from_slice(&chunk[..unpadded_bytes_per_row as usize]);
    }

    drop(data); // TODO is this necessary?
    buffer.unmap();

    Ok(pixels)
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
