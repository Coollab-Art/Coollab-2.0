use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::{PooledTexture, TexturePool, TextureSpec, max_mip_levels};
use crate::prelude::*;
use image::GenericImageView;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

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
            // TODO(ColorSpace): this is a temporary fix to make hdr look correct, find a better solution
            // (used to be Rgba8Unorm instead of Rgba32Float but we need the extra precision for HDR)
            ColorSpace::LinearRgb => wgpu::TextureFormat::Rgba32Float,
        }
    }
}

/// Image data with optional CPU and GPU representations.
/// GPU textures are cached per format via interior mutability - clones share the same cache,
/// so converting to GPU in one clone makes it available to all others.
/// See `23-ImageData and ImageLibrary.md` and `3-ImageLibrary.md`.
#[derive(Clone)]
pub struct ImageData {
    cpu: Option<CpuImage>,
    color_space: ColorSpace, // TODO(Image) should be attached to the cpu image, because we might have several instances of the cpu data, one for each color space
    gpu_cache: Arc<Mutex<Vec<PooledTexture>>>,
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
        debug.finish()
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
    pub fn from_cpu(image: CpuImage, color_space: ColorSpace) -> Self {
        Self {
            cpu: Some(image),
            color_space,
            gpu_cache: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn from_gpu(texture: PooledTexture, color_space: ColorSpace) -> Self {
        Self {
            cpu: None,
            color_space,
            gpu_cache: Arc::new(Mutex::new(vec![texture])),
        }
    }

    pub fn color_space(&self) -> ColorSpace {
        self.color_space
    }

    pub fn ref_count(&self) -> usize {
        // We count via the gpu_cache Arc since it's always present (non-optional), and all Arcs in ImageData are cloned together so their counts stay in sync.
        Arc::strong_count(&self.gpu_cache)
    }

    pub fn size(&self) -> Result<ImageSize> {
        if let Some(texture) = self
            .gpu_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .first()
        {
            return ImageSize::new(texture.width(), texture.height());
        }
        if let Some(cpu) = &self.cpu {
            let (width, height) = cpu.0.dimensions();
            return ImageSize::new(width, height);
        }
        Err(internal_error!(
            "ImageData has no data at all (neither cpu nor gpu)"
        ))
    }

    pub fn resized(
        &self,
        target_size: ImageSize,
        settings: ResizeBehaviour,
        ctx: &mut TextureContext<'_>,
    ) -> Result<ImageData> {
        let source_size = self.size()?;
        if source_size == target_size {
            return Ok(self.clone());
        }

        let dst_rect = settings
            .placement
            .destination_rect(source_size.aspect_ratio(), Rect::from_size(target_size));

        // Prefer GPU path if GPU data exists (it's faster to resize on the GPU than on the CPU) // TODO(Image) we should instead be told how the data is about to be used, and try to generate it in the right format
        if !self
            .gpu_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty()
        {
            return self.resized_gpu(target_size, dst_rect, settings.filter, ctx);
        }
        if self.cpu.is_some() {
            return self.resized_cpu(target_size, dst_rect, settings.filter);
        }
        Err(internal_error!(
            "ImageData has no data at all (neither cpu nor gpu)"
        ))
    }

    /// GPU deep copy into a freshly pooled texture with the same spec, so a
    /// consuming op can write into the copy while the original stays intact.
    /// Only mip 0 of the copy is written - a caller that keeps the content must
    /// regenerate mipmaps. See `126-In-Place Attachment Mutation and Copy Insertion.md`.
    pub fn deep_copy(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        ctx: &mut TextureContext<'_>,
    ) -> Result<ImageData> {
        let source = self.as_gpu_texture(ctx)?;
        let size = ImageSize::new_clamped(source.width(), source.height());
        let destination = ctx.texture_pool.acquire(
            &ctx.wgpu.device,
            &TextureSpec {
                size,
                format: source.format(),
                usage: source.usage()
                    | wgpu::TextureUsages::COPY_DST
                    | wgpu::TextureUsages::RENDER_ATTACHMENT,
                mip_level_count: source.mip_level_count(),
            },
        );

        // `copy_texture_to_texture` when the source allows it (`COPY_SRC`),
        // otherwise a blit render pass (library images are uploaded without
        // `COPY_SRC`; depth sources always have it - see `OpUninitializedDepth` - since
        // depth formats can't blit).
        if source.usage().contains(wgpu::TextureUsages::COPY_SRC) {
            encoder.copy_texture_to_texture(
                source.as_image_copy(),
                destination.as_image_copy(),
                wgpu::Extent3d {
                    width: size.width(),
                    height: size.height(),
                    depth_or_array_layers: 1,
                },
            );
        } else {
            let blitter = ctx
                .blitter_cache
                .get_or_create(&ctx.wgpu.device, source.format());
            blitter.blit(
                &ctx.wgpu.device,
                encoder,
                &source.create_view(&Default::default()),
                &destination.create_view(&wgpu::TextureViewDescriptor {
                    // Render attachment must target exactly one mip level
                    base_mip_level: 0,
                    mip_level_count: Some(1),
                    ..Default::default()
                }),
                BlitSettings {
                    dst_rect: Rect::from_size(size),
                    // Same-size blit: Nearest copies texels exactly.
                    filter: wgpu::FilterMode::Nearest,
                    src_is_srgb: false,
                },
            );
        }
        Ok(ImageData::from_gpu(destination, self.color_space()))
    }

    fn resized_gpu(
        &self,
        target_size: ImageSize,
        dst_rect: Rect<f32>,
        filter: InterpolationFilter,
        ctx: &mut TextureContext<'_>,
    ) -> Result<ImageData> {
        let source = self
            .gpu_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .first()
            .cloned()
            .internal_context("resized_gpu called but no GPU texture available")?;

        let destination = ctx.texture_pool.acquire(
            &ctx.wgpu.device,
            &TextureSpec {
                size: target_size,
                format: source.format(),
                usage: source.usage()
                    | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                mip_level_count: max_mip_levels(target_size),
            },
        );

        let blitter = ctx
            .blitter_cache
            .get_or_create(&ctx.wgpu.device, source.format());

        let mut encoder = ctx
            .wgpu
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
            &ctx.wgpu.device,
            &mut encoder,
            &source.create_view(&Default::default()),
            &dst_view,
            BlitSettings {
                dst_rect,
                filter: filter.to_wgpu(),
                src_is_srgb: false,
            },
        );

        // Generate mipmaps
        ctx.mipmap_generator
            .generate(&ctx.wgpu.device, &mut encoder, &destination);
        ctx.wgpu.submit(encoder)?;

        Ok(ImageData::from_gpu(destination, self.color_space))
    }

    fn resized_cpu(
        &self,
        target_size: ImageSize,
        dst_rect: Rect<f32>,
        filter: InterpolationFilter,
    ) -> Result<ImageData> {
        let cpu = self
            .cpu
            .as_ref()
            .internal_context("resized_cpu called but no CPU image available")?;

        let filter_type = match filter {
            InterpolationFilter::Nearest => image::imageops::FilterType::Nearest,
            InterpolationFilter::Linear => image::imageops::FilterType::Triangle,
            // TODO(Image) we could expose the nice filters that the image crate has
            // But they wouldn't be available on the GPU path, so we would have to go through CPU always which is costly, but some users might accept that tradeoff.
        };

        // Resize source to fit the destination rect dimensions
        let dst_w = dst_rect.w.round() as u32;
        let dst_h = dst_rect.h.round() as u32;
        let resized_source = cpu.0.resize_exact(dst_w.max(1), dst_h.max(1), filter_type);

        // Create transparent target and paste resized source at the correct position
        let mut target = image::DynamicImage::new_rgba8(target_size.width(), target_size.height());
        let dst_x = dst_rect.x.round() as i64;
        let dst_y = dst_rect.y.round() as i64;
        image::imageops::overlay(
            target
                .as_mut_rgba8()
                .internal_context("Failed to create RGBA8 target image")?,
            &resized_source.to_rgba8(),
            dst_x,
            dst_y,
        );

        Ok(ImageData::from_cpu(
            CpuImage(Arc::new(target)),
            self.color_space,
        ))
    }

    // TODO(Image) should also have a struct to specify the format of the texture2d we want (color space, bit depth, etc.)
    /// Returns any cached GPU texture regardless of format, converting from CPU (in the
    /// color space's default format) only on a miss. Use `as_gpu_texture_with_format` when
    /// the format matters.
    pub fn as_gpu_texture(&self, ctx: &mut TextureContext<'_>) -> Result<PooledTexture> {
        let mut cache = self
            .gpu_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(texture) = cache.first().cloned() {
            return Ok(texture);
        }
        if let Some(cpu) = &self.cpu {
            let format = self.color_space.default_texture_format();
            let texture = convert_cpu_image_to_gpu(
                ctx.wgpu,
                ctx.texture_pool,
                ctx.mipmap_generator,
                cpu,
                format,
            )?;
            cache.push(texture.clone());
            return Ok(texture);
        }
        Err(internal_error!(
            "ImageData has no data at all (neither cpu nor gpu)"
        ))
    }

    /// Returns a GPU texture in the exact requested format
    /// Use this when the format matters (e.g. presenting to a surface, downloading pixel data)
    // TODO(Image) use this function when exporting an image (is it really necessary to specify a format? since we run a blit pass anyways) and when using in output (is it necessary to ensure the right format? since we run a blit pass anyways)
    pub fn as_gpu_texture_with_format(
        &self,
        ctx: &mut TextureContext<'_>,
        format: wgpu::TextureFormat,
    ) -> Result<PooledTexture> {
        let mut cache = self
            .gpu_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(texture) = cache.iter().find(|t| t.format() == format) {
            return Ok(texture.clone());
        }
        if let Some(cpu) = &self.cpu {
            let texture = convert_cpu_image_to_gpu(
                ctx.wgpu,
                ctx.texture_pool,
                ctx.mipmap_generator,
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
        Err(internal_error!(
            "ImageData has no data at all (neither cpu nor gpu)"
        ))
    }

    /// Returns an RGBA8 image, downloading from GPU if necessary.
    pub fn to_cpu_image_rgba8(&self, ctx: &mut TextureContext<'_>) -> Result<image::RgbaImage> {
        // Fast path: if we have CPU data, convert directly without touching the GPU
        if let Some(cpu) = &self.cpu {
            return Ok(cpu.0.to_rgba8());
        }

        // Slow path: download from GPU (submit + wait immediately). A browser
        // cannot wait on the GPU: it awaits `submit_readback` from a task.
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.submit_readback(ctx)?
                .wait_and_read()?
                .into_rgba_image()
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = ctx;
            // A browser build takes the asynchronous path; reaching this is
            // our bug, not a platform limit.
            Err(internal_error!(
                "a synchronous GPU readback was requested in a browser"
            ))
        }
    }

    /// Submit GPU readback commands without blocking, enabling pipelined readback:
    /// submit for frame N, wait for frame N-1.
    pub fn submit_readback(&self, ctx: &mut TextureContext<'_>) -> Result<PendingReadback> {
        let gpu_texture = self.as_gpu_texture(ctx)?; // TODO(Image) we can probably query a specific format, and then the readback would expect that specific format and not need to convert (but might still need to copy to a texture that has COPY_SRC flag, or we always add COPY_SRC to all textures if it doesn't have much of a cost (though we are trading runtime perf for speed of export which might not be a smart tradeoff))
        submit_gpu_readback(ctx, &gpu_texture)
    }
}

/// A readback submitted to the GPU, not yet on the CPU. A future, so a task
/// awaits it without holding a thread; `wait_and_read` blocks for a caller
/// outside any lane. See `63-NDI Output.md`.
pub struct PendingReadback {
    buffer: wgpu::Buffer,
    device: wgpu::Device,
    size: ImageSize,
    unpadded_bytes_per_row: u32,
    padded_bytes_per_row: u32,
    /// `None` until the first poll asks for the mapping.
    mapping: Option<Arc<Mutex<Mapping>>>,
}

impl std::fmt::Debug for PendingReadback {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PendingReadback")
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

/// What the map callback hands the future.
#[derive(Default)]
struct Mapping {
    result: Option<std::result::Result<(), wgpu::BufferAsyncError>>,
    waker: Option<Waker>,
}

/// Raw RGBA8 pixel data downloaded from the GPU.
pub struct ReadbackData {
    pub pixels: Vec<u8>,
    pub size: ImageSize,
}

impl ReadbackData {
    pub fn into_rgba_image(self) -> Result<image::RgbaImage> {
        image::RgbaImage::from_raw(self.size.width(), self.size.height(), self.pixels)
            .internal_context("Failed to create RgbaImage from downloaded GPU pixels")
    }
}

impl PendingReadback {
    /// Blocks until the GPU is done and the pixels are here. Native only: a
    /// browser cannot wait on the GPU, it awaits the future instead.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_and_read(self) -> Result<ReadbackData> {
        let buffer_slice = self.buffer.slice(..);
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer_slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .context("GPU poll failed during readback")?;
        receiver
            .recv()
            .context("Failed to receive map_async result")?
            .context("Buffer mapping failed")?;
        self.read_mapped()
    }

    /// The pixels, once the buffer is mapped.
    fn read_mapped(&self) -> Result<ReadbackData> {
        let data = self
            .buffer
            .slice(..)
            .get_mapped_range()
            .context("Failed to map the readback buffer")?;
        // Strip row padding
        let mut pixels = Vec::with_capacity(self.size.pixels_count() as usize * 4);
        for chunk in data.chunks(self.padded_bytes_per_row as usize) {
            pixels.extend_from_slice(&chunk[..self.unpadded_bytes_per_row as usize]);
        }
        // The range must be gone before the buffer is unmapped.
        drop(data);
        self.buffer.unmap();
        Ok(ReadbackData {
            pixels,
            size: self.size,
        })
    }
}

impl Future for PendingReadback {
    type Output = Result<ReadbackData>;

    /// The map callback fires when some thread processes the GPU's completed
    /// work - a `queue.submit`, or the `Runtime::poll_device` the frame loop
    /// calls every frame since a frame may submit nothing; this poll adds a
    /// non-blocking one so a readback already done answers at once.
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mapping = match &self.mapping {
            Some(mapping) => mapping.clone(),
            None => {
                let mapping = Arc::new(Mutex::new(Mapping::default()));
                let shared = mapping.clone();
                self.buffer
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, move |result| {
                        let waker = {
                            let mut mapping = utils::lock(&shared);
                            mapping.result = Some(result);
                            mapping.waker.take()
                        };
                        // Outside the lock: the wake may poll this future.
                        if let Some(waker) = waker {
                            waker.wake();
                        }
                    });
                self.mapping = Some(mapping.clone());
                mapping
            }
        };
        // Before the lock: the callback may fire from inside this call, on
        // this very thread, and it takes the lock.
        if let Err(error) = self.device.poll(wgpu::PollType::Poll) {
            return Poll::Ready(Err(
                Error::from(error).context("the GPU failed while reading an image back")
            ));
        }
        let mapped = {
            let mut mapping = utils::lock(&mapping);
            match mapping.result.take() {
                Some(mapped) => mapped,
                None => {
                    mapping.waker = Some(cx.waker().clone());
                    return Poll::Pending;
                }
            }
        };
        Poll::Ready(
            mapped
                .context("Buffer mapping failed")
                .and_then(|()| self.read_mapped()),
        )
    }
}

/// Submit GPU readback commands for an RGBA8 texture without blocking.
fn submit_gpu_readback(
    ctx: &mut TextureContext<'_>,
    texture: &wgpu::Texture,
) -> Result<PendingReadback> {
    let width = texture.width();
    let height = texture.height();

    // Copy to our texture to make sure it's in the right format
    let staging_texture = ctx.texture_pool.acquire(
        &ctx.wgpu.device,
        &TextureSpec {
            size: ImageSize::new_clamped(width, height),
            format: wgpu::TextureFormat::Rgba8Unorm, // Rgba8Unorm round-trips 8-bit values perfectly and is compatible with the TextureBlitter (which outputs vec4<f32>). Rgba8Uint would require a separate blit shader for no precision benefit.
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            mip_level_count: 1,
        },
    );

    let blitter = ctx
        .blitter_cache
        .get_or_create(&ctx.wgpu.device, wgpu::TextureFormat::Rgba8Unorm);
    let mut encoder = ctx
        .wgpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("submit_gpu_readback"),
        });
    blitter.blit(
        &ctx.wgpu.device,
        &mut encoder,
        &texture.create_view(&Default::default()),
        &staging_texture.create_view(&Default::default()),
        BlitSettings {
            dst_rect: Rect::from_size(ImageSize::new_clamped(width, height)),
            // Same-size blit: Nearest copies texels exactly.
            filter: wgpu::FilterMode::Nearest,
            src_is_srgb: false,
        },
    );

    // Copy to the buffer to get the pixels on the CPU
    let bytes_per_pixel = 4u32;
    let unpadded_bytes_per_row = width * bytes_per_pixel;
    let padded_bytes_per_row = unpadded_bytes_per_row.div_ceil(256) * 256;
    let buffer_size = padded_bytes_per_row as u64 * height as u64;

    let buffer = ctx.wgpu.device.create_buffer(&wgpu::BufferDescriptor {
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

    ctx.wgpu.submit(encoder)?;

    Ok(PendingReadback {
        buffer,
        device: ctx.wgpu.device.clone(),
        size: ImageSize::new_clamped(width, height),
        unpadded_bytes_per_row,
        padded_bytes_per_row,
        mapping: None,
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
    let (width, height) = img.dimensions();
    let size = ImageSize::new_clamped(width, height);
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
            bytes_per_row: Some(bytes_per_pixel * size.width()),
            rows_per_image: Some(size.height()),
        },
        wgpu::Extent3d {
            width: size.width(),
            height: size.height(),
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
        wgpu.submit(encoder)?;
    }

    Ok(texture)
}

/// Returns (raw bytes in the requested GPU format, bytes_per_pixel).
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
        _ => Err(unsupported_error!(
            "the texture format {format:?} cannot be converted from the CPU to the GPU yet"
        )),
    }
}
