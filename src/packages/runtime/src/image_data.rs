use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::{max_mip_levels, PooledTexture, TexturePool, TextureSpec};
use crate::prelude::*;
use image::GenericImageView;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ColorSpace {
    Srgb,
    LinearRgb,
}

impl ColorSpace {
    /// Returns `Rgba8Unorm` for both color spaces - we store raw bytes without hardware
    /// encoding/decoding, because ISF shaders work in sRGB and expect to read raw sRGB
    /// values from textures. See `59-Surface Color Space Handling.md`.
    // TODO(Image) when we have actual linear data, we need to convert linear->sRGB before storing
    // in Rgba8Unorm (e.g. via a GPU conversion pass), otherwise the values will look too dark.
    fn default_texture_format(self) -> wgpu::TextureFormat {
        match self {
            ColorSpace::Srgb => wgpu::TextureFormat::Rgba8Unorm,
            ColorSpace::LinearRgb => wgpu::TextureFormat::Rgba8Unorm,
        }
    }
}

/// Image data with optional CPU and GPU representations.
/// GPU textures are cached per format via interior mutability - clones share the same cache,
/// so converting to GPU in one clone makes it available to all others.
/// See `23-ImageData and 3-ImageLibrary.md`.
#[derive(Clone)]
pub struct ImageData {
    cpu: Option<CpuImage>,
    color_space: ColorSpace, // TODO(Image) should be attached to the cpu image, because we might have several instances of the cpu data, one for each color space
    gpu_cache: Arc<Mutex<Vec<PooledTexture>>>,
    pub ownership: DataOwnership,
}

impl std::fmt::Debug for ImageData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // try_lock so `#[instrument]` sites that capture an ImageData via Debug can't deadlock
        // or block on `gpu_cache`. Print "<locked>" instead if the mutex is currently held.
        let mut debug = f.debug_struct("ImageData");
        debug
            .field("cpu", &self.cpu)
            .field("color_space", &self.color_space);
        match self.gpu_cache.try_lock() {
            Ok(cache) => {
                let gpu_formats: Vec<wgpu::TextureFormat> =
                    cache.iter().map(|t| t.format()).collect();
                debug.field("gpu_formats", &gpu_formats);
            }
            Err(_) => {
                debug.field("gpu_formats", &"<locked>");
            }
        }
        debug.field("ownership", &self.ownership).finish()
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

    pub fn size(&self) -> Result<ImageSize> {
        if let Some(texture) = self.gpu_cache.lock().unwrap().first() {
            return Ok(ImageSize {
                width: texture.width(),
                height: texture.height(),
            });
        }
        if let Some(cpu) = &self.cpu {
            let (width, height) = cpu.0.dimensions();
            return Ok(ImageSize { width, height });
        }
        Err("ImageData has no data at all (neither cpu nor gpu)".into())
    }

    pub fn resized(
        &self,
        target_size: ImageSize,
        settings: ResizeBehaviour,
        wgpu_context: &WgpuContext,
        texture_pool: &mut TexturePool,
        mipmap_generator: &mut MipmapGenerator,
        blitter_cache: &mut BlitterCache,
    ) -> Result<ImageData> {
        let source_size = self.size()?;
        if source_size == target_size {
            return Ok(self.clone());
        }

        let dst_rect = compute_destination_rect(source_size, target_size, settings.placement);

        // Prefer GPU path if GPU data exists (it's faster to resize on the GPU than on the CPU) // TODO(Image) we should instead be told how the data is about to be used, and try to generate it in the right format
        if !self.gpu_cache.lock().unwrap().is_empty() {
            return self.resized_gpu(
                target_size,
                dst_rect,
                settings.filter,
                wgpu_context,
                texture_pool,
                mipmap_generator,
                blitter_cache,
            );
        }
        if self.cpu.is_some() {
            return self.resized_cpu(target_size, dst_rect, settings.filter);
        }
        Err("ImageData has no data at all (neither cpu nor gpu)".into())
    }

    #[allow(clippy::too_many_arguments)]
    fn resized_gpu(
        &self,
        target_size: ImageSize,
        dst_rect: Rect<f32>,
        filter: ResizeFilter,
        wgpu_context: &WgpuContext,
        texture_pool: &mut TexturePool,
        mipmap_generator: &mut MipmapGenerator,
        blitter_cache: &mut BlitterCache,
    ) -> Result<ImageData> {
        let source = self
            .gpu_cache
            .lock()
            .unwrap()
            .first()
            .cloned()
            .ok_or("resized_gpu called but no GPU texture available")?;

        let destination = texture_pool.acquire(
            &wgpu_context.device,
            &TextureSpec {
                size: target_size,
                format: source.format(),
                usage: source.usage()
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                mip_level_count: max_mip_levels(target_size),
            },
        );

        let filter_mode = match filter {
            ResizeFilter::Nearest => wgpu::FilterMode::Nearest,
            ResizeFilter::Linear => wgpu::FilterMode::Linear,
        };
        let blitter =
            blitter_cache.get_or_create(&wgpu_context.device, source.format(), filter_mode);

        let mut encoder =
            wgpu_context
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("ImageData::resized_gpu()"),
                });

        let dst_view = destination.create_view(&wgpu::TextureViewDescriptor {
            base_mip_level: 0,
            mip_level_count: Some(1),
            ..Default::default()
        });

        // Clear destination first; the subsequent blit writes only `dst_rect`.
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ImageData::resized_gpu()"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &dst_view,
                depth_slice: None,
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

        blitter.blit(
            &wgpu_context.device,
            &mut encoder,
            &source.create_view(&Default::default()),
            &dst_view,
            Some(dst_rect),
            false,
        );

        // Generate mipmaps
        mipmap_generator.generate(&wgpu_context.device, &mut encoder, &destination);
        wgpu_context.queue.submit([encoder.finish()]);

        Ok(ImageData::from_gpu(
            destination,
            self.color_space,
            DataOwnership::WontChange,
        ))
    }

    fn resized_cpu(
        &self,
        target_size: ImageSize,
        dst_rect: Rect<f32>,
        filter: ResizeFilter,
    ) -> Result<ImageData> {
        let cpu = self
            .cpu
            .as_ref()
            .ok_or("resized_cpu called but no CPU image available")?;

        let filter_type = match filter {
            ResizeFilter::Nearest => image::imageops::FilterType::Nearest,
            ResizeFilter::Linear => image::imageops::FilterType::Triangle,
            // TODO(Image) we could expose the nice filters that the image crate has
            // But they wouldn't be available on the GPU path, so we would have to go through CPU always which is costly, but some users might accept that tradeoff.
        };

        // Resize source to fit the destination rect dimensions
        let dst_w = dst_rect.w.round() as u32;
        let dst_h = dst_rect.h.round() as u32;
        let resized_source = cpu.0.resize_exact(dst_w.max(1), dst_h.max(1), filter_type);

        // Create transparent target and paste resized source at the correct position
        let mut target = image::DynamicImage::new_rgba8(target_size.width, target_size.height);
        let dst_x = dst_rect.x.round() as i64;
        let dst_y = dst_rect.y.round() as i64;
        image::imageops::overlay(
            target
                .as_mut_rgba8()
                .ok_or("Failed to create RGBA8 target image")?,
            &resized_source.to_rgba8(),
            dst_x,
            dst_y,
        );

        Ok(ImageData::from_cpu(
            CpuImage(Arc::new(target)),
            self.color_space,
            DataOwnership::WontChange,
        ))
    }

    // TODO(Image) should also have a struct to specify the format of the texture2d we want (color space, bit depth, etc.)
    /// Returns a GPU texture, converting from CPU if necessary.
    /// If a GPU texture is already cached (in any format), returns it directly.
    /// Otherwise converts from CPU using Rgba8UnormSrgb as default format.
    /// The result is cached - subsequent calls are free.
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
            let texture = convert_cpu_image_to_gpu(
                wgpu_context,
                texture_pool,
                mipmap_generator,
                cpu,
                format,
            )?;
            cache.push(texture.clone());
            return Ok(texture);
        }
        debug_assert!(false, "ImageData has no data at all (neither cpu nor gpu)");
        Err("ImageData has no data at all (neither cpu nor gpu)".into())
    }

    /// Returns a GPU texture in the exact requested format
    /// Use this when the format matters (e.g. presenting to a surface, downloading pixel data)
    // TODO(Image) use this function when exporting an image (is it really necessary to specify a format? since we run a blit pass anyways) and when using in output (is it necessary to ensure the right format? since we run a blit pass anyways)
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
            let texture = convert_cpu_image_to_gpu(
                wgpu_context,
                texture_pool,
                mipmap_generator,
                cpu,
                format,
            )?;
            cache.push(texture.clone());
            return Ok(texture);
        }
        if !cache.is_empty() {
            // TODO(Image) proper GPU->GPU format conversion via a blit render pass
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
        blitter_cache: &mut BlitterCache,
    ) -> Result<image::RgbaImage> {
        // Fast path: if we have CPU data, convert directly without touching the GPU
        if let Some(cpu) = &self.cpu {
            return Ok(cpu.0.to_rgba8());
        }

        // Slow path: download from GPU (submit + wait immediately)
        let pending =
            self.submit_readback(wgpu_context, texture_pool, mipmap_generator, blitter_cache)?;
        let data = pending.wait_and_read(&wgpu_context.device)?;
        image::RgbaImage::from_raw(data.size.width, data.size.height, data.pixels)
            .ok_or_else(|| "Failed to create RgbaImage from downloaded GPU pixels".into())
    }

    /// Submit GPU readback commands without blocking.
    /// Returns a `PendingReadback` that can be waited on later to get the pixel data.
    /// This enables pipelined readback: submit for frame N, wait for frame N-1.
    pub fn submit_readback(
        &self,
        wgpu_context: &WgpuContext,
        texture_pool: &mut TexturePool,
        mipmap_generator: &mut MipmapGenerator,
        blitter_cache: &mut BlitterCache,
    ) -> Result<PendingReadback> {
        let gpu_texture = self.as_gpu_texture(wgpu_context, texture_pool, mipmap_generator)?; // TODO(Image) we can probably query a specific format, and then the readback would expect that specific format and not need to convert (but might still need to copy to a texture that has COPY_SRC flag, or we always add COPY_SRC to all textures if it doesn't have much of a cost (though we are trading runtime perf for speed of export which might not be a smart tradeoff))
        submit_gpu_readback(wgpu_context, texture_pool, blitter_cache, &gpu_texture)
    }
}

/// A GPU readback that has been submitted but not yet read.
/// Call `wait_and_read()` to block until the data is available.
/// See `63-NDI Output.md`.
/// This enables pipelined readback: submit for frame N while reading frame N-1.
pub struct PendingReadback {
    buffer: wgpu::Buffer,
    size: ImageSize,
    unpadded_bytes_per_row: u32,
    padded_bytes_per_row: u32,
}

/// Raw RGBA8 pixel data downloaded from the GPU.
pub struct ReadbackData {
    pub pixels: Vec<u8>,
    pub size: ImageSize,
}

impl PendingReadback {
    /// Block until the GPU readback is complete and return raw RGBA8 pixel bytes.
    pub fn wait_and_read(self, device: &wgpu::Device) -> Result<ReadbackData> {
        let buffer_slice = self.buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer_slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });

        // TODO(Image) Wait for the GPU to finish working on the submitted work. This doesn't work on WebGPU, so we would need
        // to rely on the callback to know when the buffer is mapped. (Or maybe we just disable exporting images in the Web version?
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("GPU poll failed during readback: {e}"))?;

        receiver
            .recv()
            .map_err(|e| format!("Failed to receive map_async result: {e}"))?
            .map_err(|e| format!("Buffer mapping failed: {e}"))?;

        let data = buffer_slice.get_mapped_range();
        // Strip row padding
        let mut pixels = Vec::with_capacity(self.size.pixels_count() * 4);
        for chunk in data.chunks(self.padded_bytes_per_row as usize) {
            pixels.extend_from_slice(&chunk[..self.unpadded_bytes_per_row as usize]);
        }

        drop(data); // TODO(Image) is this necessary?
        self.buffer.unmap();

        Ok(ReadbackData {
            pixels,
            size: self.size,
        })
    }
}

/// Submit GPU readback commands for an RGBA8 texture without blocking.
/// Blits to a Rgba8Unorm staging texture, copies to a CPU-readable buffer,
/// and returns a `PendingReadback` that can be waited on later.
fn submit_gpu_readback(
    ctx: &WgpuContext,
    texture_pool: &mut TexturePool,
    blitter_cache: &mut BlitterCache,
    texture: &wgpu::Texture,
) -> Result<PendingReadback> {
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

    let blitter = blitter_cache.get_or_create(
        &ctx.device,
        wgpu::TextureFormat::Rgba8Unorm,
        wgpu::FilterMode::Linear,
    );
    let mut encoder = ctx
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("submit_gpu_readback"),
        });
    blitter.blit(
        &ctx.device,
        &mut encoder,
        &texture.create_view(&Default::default()),
        &staging_texture.create_view(&Default::default()),
        None,
        false,
    );

    // Copy to the buffer to get the pixels on the CPU
    let bytes_per_pixel = 4u32;
    let unpadded_bytes_per_row = width * bytes_per_pixel;
    let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(256) * 256;
    let buffer_size = padded_bytes_per_row as u64 * height as u64;

    let buffer = ctx.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback buffer"),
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

    Ok(PendingReadback {
        buffer,
        size: ImageSize { width, height },
        unpadded_bytes_per_row,
        padded_bytes_per_row,
    })
}

fn convert_cpu_image_to_gpu(
    wgpu: &WgpuContext,
    texture_pool: &mut TexturePool,
    mipmap_generator: &mut MipmapGenerator,
    img: &CpuImage,
    format: wgpu::TextureFormat,
) -> Result<PooledTexture> {
    let img: &image::DynamicImage = img.0.as_ref();
    let size: ImageSize = img.dimensions().into();
    let (bytes, bytes_per_pixel) = convert_image_to_format(img, format)?;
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

    Ok(texture)
}

/// Converts a DynamicImage to raw bytes in the requested GPU format.
/// Returns (bytes, bytes_per_pixel).
fn convert_image_to_format(
    img: &image::DynamicImage,
    format: wgpu::TextureFormat,
) -> Result<(Vec<u8>, u32)> {
    match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => {
            let rgba = img.to_rgba8(); // TODO(Image) we could avoid the copy if it's already in the right format
            Ok((rgba.into_raw(), 4))
        }
        wgpu::TextureFormat::Rgba32Float => {
            let rgba = img.to_rgba32f();
            let bytes: Vec<u8> = rgba.as_raw().iter().flat_map(|f| f.to_le_bytes()).collect();
            Ok((bytes, 16))
        }
        _ => Err(format!("Unsupported texture format for CPU->GPU conversion: {format:?}").into()),
    }
}

fn compute_destination_rect(
    source_size: ImageSize,
    target_size: ImageSize,
    placement: ResizePlacement,
) -> Rect<f32> {
    let source_w = source_size.width as f32;
    let source_h = source_size.height as f32;
    let target_w = target_size.width as f32;
    let target_h = target_size.height as f32;

    match placement {
        ResizePlacement::Fit => {
            let scale_x = target_w / source_w;
            let scale_y = target_h / source_h;
            let scale = scale_x.min(scale_y);
            let scaled_w = source_w * scale;
            let scaled_h = source_h * scale;
            Rect {
                x: (target_w - scaled_w) / 2.,
                y: (target_h - scaled_h) / 2.,
                w: scaled_w,
                h: scaled_h,
            }
        }
        ResizePlacement::FitX => {
            let scale = target_w / source_w;
            let scaled_h = source_h * scale;
            Rect {
                x: 0.,
                y: (target_h - scaled_h) / 2.,
                w: target_w,
                h: scaled_h,
            }
        }
        ResizePlacement::FitY => {
            let scale = target_h / source_h;
            let scaled_w = source_w * scale;
            Rect {
                x: (target_w - scaled_w) / 2.,
                y: 0.,
                w: scaled_w,
                h: target_h,
            }
        }
        ResizePlacement::Stretch => Rect {
            x: 0.,
            y: 0.,
            w: target_w,
            h: target_h,
        },
    }
}
