use crate::prelude::*;
use image::GenericImageView;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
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

/// An image: what identifies its pixels, its color space, and the one
/// representation it was made as - pixels on the CPU, or a texture. Its
/// upload to the GPU, when needed, is a store entry keyed by its key and
/// format, shared by every image of that key and dropped on its own.
/// See `221-ImageData as a Handle.md`.
#[derive(Clone, Debug)]
pub struct ImageData {
    /// Two images of one key hold the same pixels. An op's output takes its
    /// op's (`GpuContext::output_key`); an image made from another derives
    /// one from what it was made from.
    key: Key,
    content: ImageContent,
    color_space: ColorSpace, // TODO(Image) should be attached to the cpu image, because we might have several instances of the cpu data, one for each color space
}

#[derive(Clone, Debug)]
enum ImageContent {
    Cpu(CpuImage),
    Gpu(PooledTexture),
}

/// Whether a write reads the image's content first
/// (`ImageData::into_writable`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WriteMode {
    /// The write reads the content first - a render pass loading its
    /// attachment: a shared image is copied.
    Update,
    /// The content is dead - a render pass clearing its attachment: a
    /// shared image is replaced by a fresh texture, never copied.
    Overwrite,
}

#[derive(Clone)]
pub struct CpuImage(pub Arc<image::DynamicImage>);

impl CpuImage {
    /// Whether nothing else holds its pixels.
    fn is_uniquely_held(&self) -> bool {
        Arc::strong_count(&self.0) == 1
    }
}

impl std::fmt::Debug for CpuImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("CpuImage")
            .field(&format_args!("{}x{}", self.0.width(), self.0.height()))
            .finish()
    }
}

impl ImageData {
    pub fn from_cpu(key: Key, image: CpuImage, color_space: ColorSpace) -> Self {
        Self {
            key,
            content: ImageContent::Cpu(image),
            color_space,
        }
    }

    /// A `size`-sized image of one color (0.0-1.0, sRGB, straight alpha),
    /// built on the CPU and uploaded by its first GPU reader.
    // TODO(Image) use a custom color type which supports all color spaces and alpha spaces
    // TODO(Perf) for large uniforms, clear a GPU texture to the color instead of
    // allocating + uploading a full CPU image.
    pub fn flat_color(key: Key, r: f32, g: f32, b: f32, a: f32, size: ImageSize) -> Self {
        let pixel = image::Rgba([
            (r * 255.).clamp(0., 255.) as u8,
            (g * 255.).clamp(0., 255.) as u8,
            (b * 255.).clamp(0., 255.) as u8,
            (a * 255.).clamp(0., 255.) as u8,
        ]);
        Self::from_cpu(
            key,
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_pixel(size.width(), size.height(), pixel),
            ))),
            ColorSpace::Srgb,
        )
    }

    pub fn from_gpu(key: Key, texture: PooledTexture, color_space: ColorSpace) -> Self {
        Self {
            key,
            content: ImageContent::Gpu(texture),
            color_space,
        }
    }

    pub fn key(&self) -> Key {
        self.key
    }

    pub fn color_space(&self) -> ColorSpace {
        self.color_space
    }

    pub fn size(&self) -> Result<ImageSize> {
        match &self.content {
            ImageContent::Cpu(cpu) => {
                let (width, height) = cpu.0.dimensions();
                ImageSize::new(width, height)
            }
            ImageContent::Gpu(texture) => ImageSize::new(texture.width(), texture.height()),
        }
    }

    /// On the GPU when the image already is - made there, or its pixels
    /// uploaded - since the GPU resizes faster, and on the CPU otherwise.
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
        let key = Key::of(&(self.key, target_size, settings));
        let dst_rect = settings
            .placement
            .destination_rect(source_size.aspect_ratio(), Rect::from_size(target_size));

        // TODO(Image) we should instead be told how the data is about to be used, and try to generate it in the right format
        match &self.content {
            ImageContent::Gpu(texture) => {
                self.resized_gpu(key, texture, target_size, dst_rect, settings.filter, ctx)
            }
            ImageContent::Cpu(cpu) => match self.existing_upload(ctx) {
                Some(texture) => {
                    self.resized_gpu(key, &texture, target_size, dst_rect, settings.filter, ctx)
                }
                None => self.resized_cpu(key, cpu, target_size, dst_rect, settings.filter),
            },
        }
    }

    /// The image an op writes into, under `key`, the op's output key: the
    /// image itself when the op holds it alone, otherwise a copy for
    /// `WriteMode::Update` and a fresh texture for `WriteMode::Overwrite`. A
    /// CPU image the op holds alone is uploaded straight into the texture
    /// written, keeping no upload. The op must own the image
    /// (`GpuContext::take`); only mip 0 is written. See
    /// `225-Ownership and In-Place Writes.md`.
    pub fn into_writable(
        self,
        key: Key,
        mode: WriteMode,
        ctx: &mut TextureContext<'_>,
    ) -> Result<ImageData> {
        match (&self.content, mode) {
            (ImageContent::Gpu(texture), _)
                if texture.is_uniquely_held() && allows_render_write(texture.spec()) =>
            {
                Ok(ImageData { key, ..self })
            }
            (ImageContent::Gpu(texture), WriteMode::Update) => {
                copied(texture, key, self.color_space, ctx)
            }
            (ImageContent::Cpu(cpu), WriteMode::Update)
                if cpu.is_uniquely_held() && self.existing_upload(ctx).is_none() =>
            {
                self.uploaded_into_writable(cpu, key, ctx)
            }
            (ImageContent::Cpu(_), WriteMode::Update) => {
                let upload = self.as_gpu_texture(ctx)?;
                copied(&upload, key, self.color_space, ctx)
            }
            (ImageContent::Gpu(texture), WriteMode::Overwrite) => {
                let fresh = ctx.acquire_texture(&writable_spec(texture.spec()))?;
                Ok(ImageData::from_gpu(key, fresh, self.color_space))
            }
            (ImageContent::Cpu(_), WriteMode::Overwrite) => {
                let fresh = ctx.acquire_texture(&self.cpu_writable_spec()?)?;
                Ok(ImageData::from_gpu(key, fresh, self.color_space))
            }
        }
    }

    /// `cpu`'s pixels uploaded straight into a texture a pass can write.
    fn uploaded_into_writable(
        &self,
        cpu: &CpuImage,
        key: Key,
        ctx: &mut TextureContext<'_>,
    ) -> Result<ImageData> {
        let texture = ctx.acquire_texture(&self.cpu_writable_spec()?)?;
        write_cpu_pixels(ctx, &texture, cpu, self.color_space.default_texture_format())?;
        Ok(ImageData::from_gpu(key, texture, self.color_space))
    }

    /// The texture a pass writes the image into when it is on the CPU.
    fn cpu_writable_spec(&self) -> Result<TextureSpec> {
        Ok(writable_spec(upload_spec(
            self.size()?,
            self.color_space.default_texture_format(),
        )))
    }

    fn resized_gpu(
        &self,
        key: Key,
        source: &wgpu::Texture,
        target_size: ImageSize,
        dst_rect: Rect<f32>,
        filter: InterpolationFilter,
        ctx: &mut TextureContext<'_>,
    ) -> Result<ImageData> {
        let destination = ctx.acquire_texture(&TextureSpec {
            size: target_size,
            format: source.format(),
            usage: source.usage()
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            mip_level_count: max_mip_levels(target_size),
        })?;

        let blitter = ctx.blitter(source.format());

        let encoder = ctx.frame.encoder();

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
            &ctx.gpu.device,
            encoder,
            &source.create_view(&Default::default()),
            &dst_view,
            BlitSettings {
                dst_rect,
                filter: filter.to_wgpu(),
                src_is_srgb: false,
            },
        );
        ctx.generate_mipmaps(&destination);

        Ok(ImageData::from_gpu(key, destination, self.color_space))
    }

    fn resized_cpu(
        &self,
        key: Key,
        cpu: &CpuImage,
        target_size: ImageSize,
        dst_rect: Rect<f32>,
        filter: InterpolationFilter,
    ) -> Result<ImageData> {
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
            key,
            CpuImage(Arc::new(target)),
            self.color_space,
        ))
    }

    // TODO(Image) should also have a struct to specify the format of the texture2d we want (color space, bit depth, etc.)
    /// The image as a texture: its own, or its pixels uploaded in the color
    /// space's default format - once for every image of its key, kept in the
    /// store when its key is asked for again in a later pull.
    pub fn as_gpu_texture(&self, ctx: &mut TextureContext<'_>) -> Result<PooledTexture> {
        let cpu = match &self.content {
            ImageContent::Gpu(texture) => return Ok(texture.clone()),
            ImageContent::Cpu(cpu) => cpu,
        };
        if let Some(texture) = self.existing_upload(ctx) {
            return Ok(texture);
        }
        let texture =
            convert_cpu_image_to_gpu(ctx, cpu, self.color_space.default_texture_format())?;
        let key = self.upload_key();
        let upload = Arc::new(KeyedOutputs {
            key,
            outputs: vec![Data::Image(ImageData::from_gpu(
                self.key,
                texture.clone(),
                self.color_space,
            ))],
            warnings: Vec::new(),
        });
        let (_, asked_before) = ctx.store.ask_for(key);
        if asked_before {
            ctx.frame.publish_on_submit(upload);
        } else {
            ctx.frame.hold_for_the_frame(upload);
        }
        Ok(texture)
    }

    /// The upload of its pixels, by this frame or an earlier one.
    fn existing_upload(&self, ctx: &TextureContext<'_>) -> Option<PooledTexture> {
        let key = self.upload_key();
        let upload = ctx.frame.held(key).or_else(|| ctx.store.get(key))?;
        match upload.outputs.first() {
            Some(Data::Image(ImageData {
                content: ImageContent::Gpu(texture),
                ..
            })) => Some(texture.clone()),
            _ => None,
        }
    }

    /// What the upload of its pixels is kept under.
    fn upload_key(&self) -> Key {
        Key::of(&(self.key, self.color_space.default_texture_format()))
    }

    /// What its pixels take in RAM, when they are there.
    pub(crate) fn cpu_bytes(&self) -> u64 {
        match &self.content {
            ImageContent::Cpu(cpu) => cpu.0.as_bytes().len() as u64,
            ImageContent::Gpu(_) => 0,
        }
    }

    /// Whether it was made on the GPU, so a device loss takes it.
    pub(crate) fn is_made_on_gpu(&self) -> bool {
        matches!(self.content, ImageContent::Gpu(_))
    }

    /// Returns an RGBA8 image, downloading from GPU if necessary.
    pub fn to_cpu_image_rgba8(&self, ctx: &mut TextureContext<'_>) -> Result<image::RgbaImage> {
        // Fast path: if we have CPU data, convert directly without touching the GPU
        if let ImageContent::Cpu(cpu) = &self.content {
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

/// Records a readback of `texture` as RGBA8 and submits the frame: the one
/// explicit mid-pull submit, since the CPU can only map what was submitted.
fn submit_gpu_readback(
    ctx: &mut TextureContext<'_>,
    texture: &wgpu::Texture,
) -> Result<PendingReadback> {
    let width = texture.width();
    let height = texture.height();

    // Copy to our texture to make sure it's in the right format
    let staging_texture = ctx.acquire_texture(&TextureSpec {
        size: ImageSize::new_clamped(width, height),
        format: wgpu::TextureFormat::Rgba8Unorm, // Rgba8Unorm round-trips 8-bit values perfectly and is compatible with the TextureBlitter (which outputs vec4<f32>). Rgba8Uint would require a separate blit shader for no precision benefit.
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        mip_level_count: 1,
    })?;

    let blitter = ctx.blitter(wgpu::TextureFormat::Rgba8Unorm);
    let encoder = ctx.frame.encoder();
    blitter.blit(
        &ctx.gpu.device,
        encoder,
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

    let buffer = ctx.gpu.device.create_buffer(&wgpu::BufferDescriptor {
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

    ctx.frame.flush()?;

    Ok(PendingReadback {
        buffer,
        device: ctx.gpu.device.clone(),
        size: ImageSize::new_clamped(width, height),
        unpadded_bytes_per_row,
        padded_bytes_per_row,
        mapping: None,
    })
}

/// `source` copied on the GPU into a fresh texture of its spec, which a
/// consuming op can write while the original stays intact: `key` is what the
/// copy will hold once written.
fn copied(
    source: &PooledTexture,
    key: Key,
    color_space: ColorSpace,
    ctx: &mut TextureContext<'_>,
) -> Result<ImageData> {
    let size = ImageSize::new_clamped(source.width(), source.height());
    let destination = ctx.acquire_texture(&writable_spec(source.spec()))?;

    // `copy_texture_to_texture` when the source allows it (`COPY_SRC`),
    // otherwise a blit render pass. Depth sources always have it - see
    // `OpUninitializedDepth` - since depth formats can't blit.
    if source.usage().contains(wgpu::TextureUsages::COPY_SRC) {
        ctx.frame.encoder().copy_texture_to_texture(
            source.as_image_copy(),
            destination.as_image_copy(),
            wgpu::Extent3d {
                width: size.width(),
                height: size.height(),
                depth_or_array_layers: 1,
            },
        );
    } else {
        let blitter = ctx.blitter(source.format());
        blitter.blit(
            &ctx.gpu.device,
            ctx.frame.encoder(),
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
    Ok(ImageData::from_gpu(key, destination, color_space))
}

fn convert_cpu_image_to_gpu(
    ctx: &mut TextureContext<'_>,
    img: &CpuImage,
    format: wgpu::TextureFormat,
) -> Result<PooledTexture> {
    let (width, height) = img.0.dimensions();
    let texture = ctx.acquire_texture(&upload_spec(
        ImageSize::new_clamped(width, height),
        format,
    ))?;
    write_cpu_pixels(ctx, &texture, img, format)?;
    ctx.generate_mipmaps(&texture);
    Ok(texture)
}

/// Uploads `img` into mip 0 of `texture`, a `format` texture of its size.
fn write_cpu_pixels(
    ctx: &mut TextureContext<'_>,
    texture: &wgpu::Texture,
    img: &CpuImage,
    format: wgpu::TextureFormat,
) -> Result<()> {
    let img: &image::DynamicImage = img.0.as_ref();
    let (width, height) = img.dimensions();
    let size = ImageSize::new_clamped(width, height);
    let (bytes, bytes_per_pixel) = convert_image_to_format(img, format)?;
    ctx.frame
        .write_texture(texture, &bytes, bytes_per_pixel * size.width(), size)
}

/// The texture CPU pixels of `size` are uploaded into.
pub(crate) fn upload_spec(size: ImageSize, format: wgpu::TextureFormat) -> TextureSpec {
    TextureSpec {
        size,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            // A pass writing a copy of the upload copies it, rather than blitting it.
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::RENDER_ATTACHMENT, // Needed for mipmap generation
        mip_level_count: max_mip_levels(size),
    }
}

/// `spec`, plus the usages a copy into it and a render pass need.
fn writable_spec(spec: TextureSpec) -> TextureSpec {
    TextureSpec {
        usage: spec.usage | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::RENDER_ATTACHMENT,
        ..spec
    }
}

/// Whether a render pass can write a texture of `spec` in place.
fn allows_render_write(spec: TextureSpec) -> bool {
    spec.usage.contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::gpu::cache_store::texture_bytes;
    use crate::gpu::frame_encoder::STAGING_CHUNK_SIZE;

    fn red(key: u8) -> ImageData {
        ImageData::flat_color(Key::of(&key), 1., 0., 0., 1., ImageSize::new(4, 4).unwrap())
    }

    /// The upload is the key's, not the image's: within a frame, and once
    /// its key is asked for in a second pull, in later ones from the store.
    #[test]
    fn two_images_of_one_key_upload_once() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let first_pull = uploads_in_pull(&runtime, &store, 1, &[red(1), red(1), red(2)]);
        assert_eq!(first_pull[0], first_pull[1]);
        assert_ne!(first_pull[0], first_pull[2]);
        let second_pull = uploads_in_pull(&runtime, &store, 2, &[red(1)]);
        let third_pull = uploads_in_pull(&runtime, &store, 3, &[red(1)]);
        assert_eq!(second_pull, third_pull);
    }

    /// A CPU image made writable while its upload exists is copied from that
    /// upload, not uploaded again, and never written in the upload itself:
    /// the upload is painted green, so the written image shows which one it
    /// came from.
    #[test]
    fn a_cpu_image_made_writable_is_copied_from_its_existing_upload() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let image = red(1);
            let size = image.size().unwrap();
            let upload = image.as_gpu_texture(ctx).unwrap();
            let green = [0, 255, 0, 255].repeat(size.pixels_count() as usize);
            ctx.frame
                .write_texture(&upload, &green, 4 * size.width(), size)
                .unwrap();
            let written = image
                .into_writable(Key::of(&2u8), WriteMode::Update, ctx)
                .unwrap();
            assert_ne!(*written.as_gpu_texture(ctx).unwrap(), *upload);
            let pixels = written.to_cpu_image_rgba8(ctx).unwrap();
            assert_eq!(pixels.get_pixel(0, 0).0, [0, 255, 0, 255]);
        });
    }

    /// A CPU image a later op also reads is converted and uploaded once: its
    /// write copies from the shared upload, which the later reader finds, so
    /// the frame makes that upload and the target and nothing else.
    #[test]
    fn a_cpu_image_also_read_later_is_uploaded_once() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let image = red(1);
        let later_reader = image.clone();
        let spec = upload_spec(image.size().unwrap(), wgpu::TextureFormat::Rgba8Unorm);
        in_frame(&runtime, &store, 1, |ctx| {
            let written = image
                .into_writable(Key::of(&2u8), WriteMode::Update, ctx)
                .unwrap();
            let upload = later_reader.existing_upload(ctx).unwrap();
            assert_ne!(*written.as_gpu_texture(ctx).unwrap(), *upload);
        });
        assert_eq!(store.bytes_in_use().vram, 2 * texture_bytes(&spec));
    }

    /// The uploads `images` get in one frame of pull `pull`.
    fn uploads_in_pull(
        runtime: &Runtime,
        store: &CacheStore,
        pull: u64,
        images: &[ImageData],
    ) -> Vec<wgpu::Texture> {
        in_frame(runtime, store, pull, |ctx| {
            images
                .iter()
                .map(|image| (*image.as_gpu_texture(ctx).unwrap()).clone())
                .collect()
        })
    }

    /// `work` recorded in one frame of pull `pull`, then submitted.
    fn in_frame<T>(
        runtime: &Runtime,
        store: &CacheStore,
        pull: u64,
        work: impl FnOnce(&mut TextureContext<'_>) -> T,
    ) -> T {
        store.begin_pull(PullId(pull));
        let gpu = runtime.gpu();
        let mut frame = FrameEncoder::new(
            gpu.clone(),
            wgpu::util::StagingBelt::new(gpu.device.clone(), STAGING_CHUNK_SIZE),
            store.clone(),
        );
        let result = work(&mut TextureContext {
            gpu,
            store,
            frame: &mut frame,
        });
        frame.flush().unwrap();
        result
    }
}
