use crate::counters::Counter;
use crate::gpu::cache_store::KeyAsked;
use crate::gpu::frame_encoder::padded_bytes_per_row;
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
    /// `Rgba8Unorm` for sRGB: raw bytes without hardware encoding/decoding, because ISF
    /// shaders work in sRGB and expect to read raw sRGB values from textures (see
    /// `59-Surface Color Space Handling.md`). `Rgba32Float` for linear RGB, whose HDR
    /// values 8 bits would clamp and quantize.
    // TODO(Image) linear data is stored as is, never converted to the sRGB the shaders expect,
    // so it looks too dark (e.g. convert it via a GPU conversion pass).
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
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum WriteMode {
    /// The write reads the content first - a render pass loading its
    /// attachment: a shared image is copied.
    Update,
    /// The content is dead - a render pass clearing its attachment: a
    /// shared image is replaced by a fresh texture, never copied.
    Overwrite,
}

/// What a pass needs of a texture it writes or binds for storage: the usage
/// it is bound with, and the format its shader declares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TextureRequirement {
    pub usage: wgpu::TextureUsages,
    pub format: wgpu::TextureFormat,
}

impl TextureSpec {
    /// Whether a texture of this spec can be used as it is where `required`.
    fn allows(self, required: TextureRequirement) -> bool {
        self.usage.contains(required.usage) && self.format == required.format
    }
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
            ImageContent::Gpu(texture) => Ok(texture.spec().size),
        }
    }

    /// On the GPU when the image already is - made there, or its pixels
    /// uploaded - since the GPU resizes faster, and on the CPU otherwise. The
    /// two filter differently, so each derives a key of its own.
    pub fn resized(
        &self,
        target_size: ImageSize,
        settings: ResizeBehaviour,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        let source_size = self.size()?;
        if source_size == target_size {
            return Ok(self.clone());
        }
        ctx.frame.count(Counter::Resizes);
        let key = |resized_on: ResizedOn| Key::of(&(self.key, target_size, settings, resized_on));
        let destination_rect = settings
            .placement
            .destination_rect(source_size.aspect_ratio(), Rect::from_size(target_size));

        // TODO(Image) we should instead be told how the data is about to be used, and try to generate it in the right format
        let texture = match &self.content {
            ImageContent::Gpu(texture) => texture.clone(),
            ImageContent::Cpu(cpu) => match self.existing_upload(ctx) {
                Some(upload) => upload,
                None => {
                    return self.resized_cpu(
                        key(ResizedOn::Cpu),
                        cpu,
                        target_size,
                        destination_rect,
                        settings.filter,
                    );
                }
            },
        };
        self.resized_gpu(
            key(ResizedOn::Gpu),
            &texture,
            target_size,
            destination_rect,
            settings.filter,
            ctx,
        )
    }

    /// The image an op writes, as `required`, under `key`, the op's output
    /// key: the image itself when the op holds it alone (`GpuContext::take`)
    /// and its usage and format fit, otherwise a copy for `Update` or a fresh
    /// texture for `Overwrite`. A mipmapped image is never written in place:
    /// its levels would go stale. See `225-Ownership and In-Place Writes.md`.
    pub fn into_writable(
        self,
        key: Key,
        mode: WriteMode,
        required: TextureRequirement,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        match (&self.content, mode) {
            (ImageContent::Gpu(texture), _)
                if texture.is_uniquely_held()
                    && texture.spec().allows(required)
                    && !texture.has_mip_chain() =>
            {
                ctx.frame.count(Counter::InPlaceWrites);
                Ok(ImageData { key, ..self })
            }
            (ImageContent::Gpu(texture), WriteMode::Update) => Ok(ImageData::from_gpu(
                key,
                copied(texture, required, ctx)?,
                self.color_space,
            )),
            // A CPU image the op holds alone is uploaded straight into the
            // texture written, keeping no upload.
            (ImageContent::Cpu(cpu), WriteMode::Update)
                if cpu.is_uniquely_held()
                    && required.format == self.color_space.default_texture_format()
                    && self.existing_upload(ctx).is_none() =>
            {
                ctx.frame.count(Counter::InPlaceWrites);
                self.uploaded_into_writable(cpu, key, required, ctx)
            }
            (ImageContent::Cpu(_), WriteMode::Update) => {
                let upload = self.to_gpu_texture(ctx)?;
                Ok(ImageData::from_gpu(
                    key,
                    copied(&upload, required, ctx)?,
                    self.color_space,
                ))
            }
            (ImageContent::Gpu(texture), WriteMode::Overwrite) => {
                let fresh = ctx.acquire_texture(&writable_spec(
                    texture.spec(),
                    required,
                    ctx.gpu.device.features(),
                ))?;
                Ok(ImageData::from_gpu(key, fresh, self.color_space))
            }
            (ImageContent::Cpu(_), WriteMode::Overwrite) => {
                let fresh = ctx.acquire_texture(&self.cpu_writable_spec(required, ctx)?)?;
                Ok(ImageData::from_gpu(key, fresh, self.color_space))
            }
        }
    }

    /// The image as a texture a pass binds as `required` without writing it:
    /// its own when it fits, a copy in `required.format` otherwise.
    pub fn bindable_texture(
        &self,
        required: TextureRequirement,
        ctx: &mut FrameContext<'_>,
    ) -> Result<PooledTexture> {
        let texture = self.to_gpu_texture(ctx)?;
        if texture.spec().allows(required) {
            return Ok(texture);
        }
        copied(&texture, required, ctx)
    }

    /// The image with its whole mip chain under `key`, or itself unchanged
    /// when it has one already or its format can't be rendered into (the
    /// levels are made by rendering `vec4f`). For a reader that samples above
    /// level 0: no other texture has levels (`240-Mipmaps Where Read.md`).
    pub fn mipmapped(&self, key: Key, ctx: &mut FrameContext<'_>) -> Result<ImageData> {
        let unchanged = || ImageData {
            key,
            ..self.clone()
        };
        let features = ctx.gpu.device.features();
        let destination = match &self.content {
            // A loaded file goes straight into the chain, with no upload beside it.
            ImageContent::Cpu(cpu) if self.existing_upload(ctx).is_none() => {
                let format = self.color_space.default_texture_format();
                if !renders_as_float(format, features) {
                    return Ok(unchanged());
                }
                upload_cpu_pixels(ctx, cpu, format, mipmapped_spec)?
            }
            _ => {
                let source = self.to_gpu_texture(ctx)?;
                if source.has_mip_chain() || !renders_as_float(source.format(), features) {
                    return Ok(unchanged());
                }
                let destination =
                    ctx.acquire_texture(&mipmapped_spec(source.spec().size, source.format()))?;
                copy_level_zero(&source, &destination, ctx)?;
                destination
            }
        };
        ctx.generate_mipmaps(&destination)?;
        Ok(ImageData::from_gpu(key, destination, self.color_space))
    }

    /// The key of [`Self::mipmapped`]'s image, for a reader outside the graph
    /// (an op's output takes the op's key).
    pub fn mipmapped_key(&self) -> Key {
        Key::of(&("mipmapped", self.key))
    }

    /// The format of its texture: its own, or the one its pixels are
    /// uploaded in.
    pub fn format(&self) -> wgpu::TextureFormat {
        match &self.content {
            ImageContent::Gpu(texture) => texture.format(),
            ImageContent::Cpu(_) => self.color_space.default_texture_format(),
        }
    }

    /// `cpu`'s pixels uploaded straight into a texture a pass can write.
    fn uploaded_into_writable(
        &self,
        cpu: &CpuImage,
        key: Key,
        required: TextureRequirement,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        let texture = ctx.acquire_texture(&self.cpu_writable_spec(required, ctx)?)?;
        write_cpu_pixels(
            ctx,
            &texture,
            cpu,
            self.color_space.default_texture_format(),
        )?;
        Ok(ImageData::from_gpu(key, texture, self.color_space))
    }

    /// The texture a pass writes the image into as `required` when it is on
    /// the CPU.
    fn cpu_writable_spec(
        &self,
        required: TextureRequirement,
        ctx: &FrameContext<'_>,
    ) -> Result<TextureSpec> {
        Ok(writable_spec(
            upload_spec(self.size()?, self.color_space.default_texture_format()),
            required,
            ctx.gpu.device.features(),
        ))
    }

    fn resized_gpu(
        &self,
        key: Key,
        source: &PooledTexture,
        target_size: ImageSize,
        destination_rect: Rect<f32>,
        filter: InterpolationFilter,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        let destination = ctx.acquire_texture(&TextureSpec {
            size: target_size,
            format: source.format(),
            usage: source.usage()
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            mip_level_count: 1,
        })?;
        // Shrinking with a Linear filter, the blit reads the source's levels
        // (`blit.wgsl`).
        let source_size = source.spec().size;
        let shrinks = target_size.width() < source_size.width()
            || target_size.height() < source_size.height();
        let mipmapped_source = if shrinks && filter == InterpolationFilter::Linear {
            Some(
                self.mipmapped(self.mipmapped_key(), ctx)?
                    .to_gpu_texture(ctx)?,
            )
        } else {
            None
        };
        let source = mipmapped_source.as_ref().unwrap_or(source);

        ctx.blit(
            source.whole_view(),
            &destination,
            BlitSettings {
                destination_rect,
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                filter: filter.to_wgpu(),
                source_is_srgb: false,
            },
        )?;

        Ok(ImageData::from_gpu(key, destination, self.color_space))
    }

    fn resized_cpu(
        &self,
        key: Key,
        cpu: &CpuImage,
        target_size: ImageSize,
        destination_rect: Rect<f32>,
        filter: InterpolationFilter,
    ) -> Result<ImageData> {
        let filter_type = match filter {
            InterpolationFilter::Nearest => image::imageops::FilterType::Nearest,
            InterpolationFilter::Linear => image::imageops::FilterType::Triangle,
            // TODO(Image) we could expose the nice filters that the image crate has
            // But they wouldn't be available on the GPU path, so we would have to go through CPU always which is costly, but some users might accept that tradeoff.
        };

        // Resize source to fit the destination rect dimensions
        // TODO(Image) the image crate's resampling clamps float pixels to 0-1, so an HDR image
        // resized on the CPU loses what is brighter than white, unlike on the GPU.
        let destination_width = destination_rect.w.round() as u32;
        let destination_height = destination_rect.h.round() as u32;
        let resized_source = cpu.0.resize_exact(
            destination_width.max(1),
            destination_height.max(1),
            filter_type,
        );

        let target = pasted_on_transparent(
            &resized_source,
            target_size,
            destination_rect.x.round() as i64,
            destination_rect.y.round() as i64,
        );
        Ok(ImageData::from_cpu(
            key,
            CpuImage(Arc::new(target)),
            self.color_space,
        ))
    }

    /// [`Self::resized`] for the output of a render, kept in the store like
    /// an op's output: an image of its own size (a loaded file, an ISF with
    /// a fixed size) is not resized again every frame of a still graph.
    pub(crate) fn fitted_to_render_size(
        &self,
        render_size: ImageSize,
        settings: ResizeBehaviour,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        if self.size()? == render_size {
            return Ok(self.clone());
        }
        let key = Key::of(&("fitted to the render size", self.key, render_size, settings));
        if let Some(kept) = ctx.frame.find_held(key).or_else(|| ctx.store.get(key))
            && let Some(Data::Image(fitted)) = kept.outputs.first()
        {
            return Ok(fitted.clone());
        }
        let fitted = self.resized(render_size, settings, ctx)?;
        let outputs = Arc::new(KeyedOutputs {
            key,
            outputs: vec![Data::Image(fitted.clone())],
            warnings: Vec::new(),
        });
        match ctx.store.get_and_record_ask(key).1 {
            KeyAsked::Again => ctx.frame.publish_on_submit(outputs, Retention::UntilIdle),
            KeyAsked::FirstTime => ctx.frame.hold_for_the_frame(outputs),
        }
        Ok(fitted)
    }

    // TODO(Image) should also have a struct to specify the format of the texture2d we want (color space, bit depth, etc.)
    /// The image as a texture: its own, or its pixels uploaded in the color
    /// space's default format - once for every image of its key, kept in the
    /// store when its key is asked for again in a later step.
    pub fn to_gpu_texture(&self, ctx: &mut FrameContext<'_>) -> Result<PooledTexture> {
        let cpu = match &self.content {
            ImageContent::Gpu(texture) => return Ok(texture.clone()),
            ImageContent::Cpu(cpu) => cpu,
        };
        if let Some(texture) = self.existing_upload(ctx) {
            return Ok(texture);
        }
        let texture = upload_cpu_pixels(
            ctx,
            cpu,
            self.color_space.default_texture_format(),
            upload_spec,
        )?;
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
        match ctx.store.get_and_record_ask(key).1 {
            KeyAsked::Again => ctx.frame.publish_on_submit(upload, Retention::UntilIdle),
            KeyAsked::FirstTime => ctx.frame.hold_for_the_frame(upload),
        }
        Ok(texture)
    }

    /// The upload of its pixels, by this frame or an earlier one.
    fn existing_upload(&self, ctx: &FrameContext<'_>) -> Option<PooledTexture> {
        let key = self.upload_key();
        let upload = ctx.frame.find_held(key).or_else(|| ctx.store.get(key))?;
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

    /// As `Data::pooled_bytes_held_alone`.
    pub(crate) fn pooled_bytes_held_alone(&self) -> u64 {
        match &self.content {
            ImageContent::Gpu(texture) => texture.bytes_held_alone(),
            ImageContent::Cpu(_) => 0,
        }
    }

    /// Whether it was made on the GPU, so a device loss takes it.
    pub(crate) fn is_made_on_gpu(&self) -> bool {
        matches!(self.content, ImageContent::Gpu(_))
    }

    /// Returns an RGBA8 image, downloading from GPU if necessary.
    pub fn to_cpu_image_rgba8(&self, ctx: &mut FrameContext<'_>) -> Result<image::RgbaImage> {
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

    /// Submits the frame recorded so far with a readback of the image,
    /// without waiting for it, enabling pipelined readback: submit for frame
    /// N, wait for frame N-1.
    pub fn submit_readback(&self, ctx: &mut FrameContext<'_>) -> Result<PendingReadback> {
        let gpu_texture = self.to_gpu_texture(ctx)?; // TODO(Image) we can probably query a specific format, and then the readback would expect that specific format and not need to convert (but might still need to copy to a texture that has COPY_SRC flag, or we always add COPY_SRC to all textures if it doesn't have much of a cost (though we are trading runtime perf for speed of export which might not be a smart tradeoff))
        submit_gpu_readback(ctx, &gpu_texture)
    }
}

/// Which side resized an image: the GPU's blitter and the CPU's filter give
/// different pixels, so it is part of the result's key.
#[derive(Hash)]
enum ResizedOn {
    Gpu,
    Cpu,
}

/// `source` pasted at `(x, y)` on a transparent image of `size`, as RGBA at
/// the source's depth: an HDR image stays float. (`DynamicImage`'s own
/// pixels are 8-bit, so pasting one `DynamicImage` on another would clamp.)
fn pasted_on_transparent(
    source: &image::DynamicImage,
    size: ImageSize,
    x: i64,
    y: i64,
) -> image::DynamicImage {
    use image::{ColorType, DynamicImage, ImageBuffer, imageops::replace};
    match source.color() {
        ColorType::Rgb32F | ColorType::Rgba32F => {
            let mut target = ImageBuffer::new(size.width(), size.height());
            replace(&mut target, &source.to_rgba32f(), x, y);
            DynamicImage::ImageRgba32F(target)
        }
        ColorType::L16 | ColorType::La16 | ColorType::Rgb16 | ColorType::Rgba16 => {
            let mut target = ImageBuffer::new(size.width(), size.height());
            replace(&mut target, &source.to_rgba16(), x, y);
            DynamicImage::ImageRgba16(target)
        }
        _ => {
            let mut target = ImageBuffer::new(size.width(), size.height());
            replace(&mut target, &source.to_rgba8(), x, y);
            DynamicImage::ImageRgba8(target)
        }
    }
}

/// A readback submitted to the GPU, not yet on the CPU. A future, so a task
/// awaits it without holding a thread; `wait_and_read` blocks for a caller
/// outside any lane. See `63-NDI Output.md`.
pub struct PendingReadback {
    /// At least `padded_bytes_per_row` times the image's height: a pooled
    /// buffer's size rounds up.
    buffer: PooledBuffer,
    device: wgpu::Device,
    size: ImageSize,
    /// `None` until the first poll asks for the mapping.
    mapping: Option<Arc<Mutex<Mapping>>>,
    /// A mapping was asked for and the buffer not unmapped since: it must
    /// be, before the pool lends it again.
    is_mapping: bool,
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
            .internal_context("making an image of the pixels read back from the GPU")
    }
}

impl PendingReadback {
    /// Blocks until the GPU is done and the pixels are here. Native only: a
    /// browser cannot wait on the GPU, it awaits the future instead.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_and_read(mut self) -> Result<ReadbackData> {
        let (sender, receiver) = std::sync::mpsc::channel();
        self.map_rows(move |result| {
            let _ = sender.send(result);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .context("waiting for the GPU to read the image back")?;
        receiver
            .recv()
            .context("receiving the readback buffer's mapping")?
            .context("mapping the readback buffer")?;
        self.read_mapped()
    }

    /// Asks for the rows to be mapped; `on_mapped` runs once they are, or
    /// once the mapping failed.
    fn map_rows(
        &mut self,
        on_mapped: impl FnOnce(std::result::Result<(), wgpu::BufferAsyncError>) + Send + 'static,
    ) {
        self.read_rows().map_async(wgpu::MapMode::Read, on_mapped);
        self.is_mapping = true;
    }

    /// The part of the buffer the rows were copied into.
    fn read_rows(&self) -> wgpu::BufferSlice<'_> {
        let (_, padded_bytes_per_row) = readback_bytes_per_row(self.size);
        let len = u64::from(padded_bytes_per_row) * u64::from(self.size.height());
        self.buffer.slice(..len)
    }

    /// The pixels, once the buffer is mapped.
    fn read_mapped(&mut self) -> Result<ReadbackData> {
        let data = self
            .read_rows()
            .get_mapped_range()
            .context("reading the mapped readback buffer")?;
        // Strip row padding
        let (unpadded_bytes_per_row, padded_bytes_per_row) = readback_bytes_per_row(self.size);
        let mut pixels = Vec::with_capacity(self.size.pixels_count() as usize * 4);
        for row in data.chunks_exact(padded_bytes_per_row as usize) {
            pixels.extend_from_slice(
                row.get(..unpadded_bytes_per_row as usize)
                    .internal_context("a padded row is shorter than the pixels it holds")?,
            );
        }
        // The range must be gone before the buffer is unmapped.
        drop(data);
        self.buffer.unmap();
        self.is_mapping = false;
        Ok(ReadbackData {
            pixels,
            size: self.size,
        })
    }
}

impl Drop for PendingReadback {
    fn drop(&mut self) {
        // Aborts a pending mapping, releases a done one: unmapping a buffer
        // that is neither is a GPU error.
        if self.is_mapping {
            self.buffer.unmap();
        }
    }
}

impl Future for PendingReadback {
    type Output = Result<ReadbackData>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        // The map callback fires when some thread processes the GPU's
        // completed work - a `queue.submit`, or a `Runtime::poll_device`,
        // since a frame may submit nothing; this poll adds a non-blocking
        // one so a readback already done answers at once.
        let mapping = match &self.mapping {
            Some(mapping) => mapping.clone(),
            None => {
                let mapping = Arc::new(Mutex::new(Mapping::default()));
                let shared = mapping.clone();
                self.map_rows(move |result| {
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
                Error::from(error).context("reading the image back from the GPU")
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
                .context("mapping the readback buffer")
                .and_then(|()| self.read_mapped()),
        )
    }
}

/// Records a readback of `texture` as RGBA8 and submits the frame: the one
/// explicit mid-pull submit, since the CPU can only map what was submitted.
fn submit_gpu_readback(
    ctx: &mut FrameContext<'_>,
    texture: &PooledTexture,
) -> Result<PendingReadback> {
    let size = texture.spec().size;
    ctx.frame.count(Counter::Readbacks);

    // Copy to our texture to make sure it's in the right format
    let staging_texture = ctx.acquire_texture(&TextureSpec {
        size,
        format: wgpu::TextureFormat::Rgba8Unorm, // Rgba8Unorm round-trips 8-bit values perfectly and is compatible with the TextureBlitter (which outputs vec4<f32>). Rgba8Uint would require a separate blit shader for no precision benefit.
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        mip_level_count: 1,
    })?;

    ctx.blit(
        texture.whole_view(),
        &staging_texture,
        BlitSettings::exact_copy(size),
    )?;

    // Copy to the buffer to get the pixels on the CPU
    let (_, padded_bytes_per_row) = readback_bytes_per_row(size);
    let buffer = ctx.store.acquire_buffer(
        ctx.gpu,
        &BufferSpec {
            size: padded_buffer_size(padded_bytes_per_row as usize * size.height() as usize),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        },
    )?;

    ctx.frame.encoder().copy_texture_to_buffer(
        staging_texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_bytes_per_row),
                rows_per_image: Some(size.height()),
            },
        },
        staging_texture.size(),
    );

    ctx.frame.flush()?;

    Ok(PendingReadback {
        buffer,
        device: ctx.gpu.device.clone(),
        size,
        mapping: None,
        is_mapping: false,
    })
}

/// What a row of a readback's RGBA8 pixels of `size` takes, then what it
/// takes in the buffer, aligned for the copy.
fn readback_bytes_per_row(size: ImageSize) -> (u32, u32) {
    let unpadded = size.width() * 4;
    (unpadded, padded_bytes_per_row(unpadded))
}

/// `source` copied on the GPU into a fresh single-level texture `required`
/// allows, which a consuming op can write while the original stays intact.
/// Errs on a conversion the blitter cannot do.
fn copied(
    source: &PooledTexture,
    required: TextureRequirement,
    ctx: &mut FrameContext<'_>,
) -> Result<PooledTexture> {
    let features = ctx.gpu.device.features();
    if !can_copy_directly(source, required.format) {
        verify_blittable(source.format(), required.format, features)?;
    }
    let destination = ctx.acquire_texture(&writable_spec(source.spec(), required, features))?;
    copy_level_zero(source, &destination, ctx)?;
    Ok(destination)
}

/// Whether `copy_texture_to_texture` can copy it into `format`: the formats
/// match and it allows it (`COPY_SRC`); otherwise a blit render pass
/// converts. Depth sources always allow it - see `OpUninitializedDepth` -
/// since depth formats can't blit.
fn can_copy_directly(source: &PooledTexture, format: wgpu::TextureFormat) -> bool {
    source.format() == format && source.usage().contains(wgpu::TextureUsages::COPY_SRC)
}

/// Level 0 of `source` copied into level 0 of `destination`, which has the
/// same size.
fn copy_level_zero(
    source: &PooledTexture,
    destination: &PooledTexture,
    ctx: &mut FrameContext<'_>,
) -> Result<()> {
    ctx.frame.count(Counter::TextureCopies);
    if can_copy_directly(source, destination.format()) {
        ctx.frame.encoder().copy_texture_to_texture(
            source.as_image_copy(),
            destination.as_image_copy(),
            source.size(),
        );
    } else {
        ctx.blit(
            source.whole_view(),
            destination,
            BlitSettings::exact_copy(source.spec().size),
        )?;
    }
    Ok(())
}

/// The blitter samples its source as float and writes `vec4f` into its
/// destination by rendering, so a depth or integer format on either side, or a
/// destination that cannot be rendered to, is refused before anything is
/// allocated or built.
fn verify_blittable(
    source: wgpu::TextureFormat,
    destination: wgpu::TextureFormat,
    features: wgpu::Features,
) -> Result<()> {
    if source.is_depth_stencil_format() || destination.is_depth_stencil_format() {
        return Err(unsupported_error!(
            "a {source:?} depth image cannot be converted to {destination:?}"
        ));
    }
    if !samples_as_float(source) || !renders_as_float(destination, features) {
        return Err(unsupported_error!(
            "a {source:?} image cannot be converted to {destination:?}: we only convert between float formats we can render to"
        ));
    }
    Ok(())
}

/// Whether a shader reads `format` as float - a unorm, snorm or float
/// format, not an integer or depth one.
fn samples_as_float(format: wgpu::TextureFormat) -> bool {
    matches!(
        format.sample_type(None, None),
        Some(wgpu::TextureSampleType::Float { .. })
    )
}

fn is_renderable(format: wgpu::TextureFormat, features: wgpu::Features) -> bool {
    format
        .guaranteed_format_features(features)
        .allowed_usages
        .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
}

/// Whether a fragment shader writing `vec4f` can render into `format`: what
/// a blit into it and its mipmap generation need.
fn renders_as_float(format: wgpu::TextureFormat, features: wgpu::Features) -> bool {
    samples_as_float(format) && is_renderable(format, features)
}

/// `spec` with `RENDER_ATTACHMENT` where its format can be rendered to.
pub(crate) fn with_render_usage_where_supported(
    spec: TextureSpec,
    features: wgpu::Features,
) -> TextureSpec {
    TextureSpec {
        usage: if is_renderable(spec.format, features) {
            spec.usage | wgpu::TextureUsages::RENDER_ATTACHMENT
        } else {
            spec.usage
        },
        ..spec
    }
}

/// A warning when converting an image from `from` to `to` loses information:
/// fewer channels, fewer bits per channel, or float to a normalized format.
pub(crate) fn narrowing_conversion(
    from: wgpu::TextureFormat,
    to: wgpu::TextureFormat,
) -> Option<Error> {
    if from == to {
        return None;
    }
    let bits_per_channel = |format: wgpu::TextureFormat| {
        Some(format.block_copy_size(None)? * 8 / u32::from(format.components()))
    };
    let fewer_channels = to.components() < from.components();
    let fewer_bits = match (bits_per_channel(from), bits_per_channel(to)) {
        (Some(from_bits), Some(to_bits)) => to_bits < from_bits,
        _ => false,
    };
    let loses_range = is_float_format(from) && !is_float_format(to);
    (fewer_channels || fewer_bits || loses_range).then(|| {
        user_error!("the image is converted from {from:?} to {to:?}, which loses information").fix(
            format!("declare {from:?} where {to:?} is declared, or feed a {to:?} image"),
        )
    })
}

/// Whether `format` stores floating-point values, unbounded unlike a
/// normalized one.
fn is_float_format(format: wgpu::TextureFormat) -> bool {
    matches!(
        format,
        wgpu::TextureFormat::R16Float
            | wgpu::TextureFormat::Rg16Float
            | wgpu::TextureFormat::Rgba16Float
            | wgpu::TextureFormat::R32Float
            | wgpu::TextureFormat::Rg32Float
            | wgpu::TextureFormat::Rgba32Float
            | wgpu::TextureFormat::Rg11b10Ufloat
            | wgpu::TextureFormat::Rgb9e5Ufloat
    )
}

/// Warns, with the op's output, when `image` used as `format` goes through a
/// conversion that loses information; `doing` says what the op was doing.
pub(crate) fn warn_if_narrowing(
    ctx: &mut GpuContext,
    image: &ImageData,
    format: wgpu::TextureFormat,
    doing: impl FnOnce() -> String,
) {
    if let Some(warning) = narrowing_conversion(image.format(), format) {
        ctx.warn(warning.context(doing()));
    }
}

/// `cpu`'s pixels uploaded into level 0 of a `format` texture of `spec`.
fn upload_cpu_pixels(
    ctx: &mut FrameContext<'_>,
    cpu: &CpuImage,
    format: wgpu::TextureFormat,
    spec: fn(ImageSize, wgpu::TextureFormat) -> TextureSpec,
) -> Result<PooledTexture> {
    let (width, height) = cpu.0.dimensions();
    let texture = ctx.acquire_texture(&spec(ImageSize::new_clamped(width, height), format))?;
    write_cpu_pixels(ctx, &texture, cpu, format)?;
    Ok(texture)
}

/// Uploads `cpu` into mip 0 of `texture`, a `format` texture of its size.
fn write_cpu_pixels(
    ctx: &mut FrameContext<'_>,
    texture: &wgpu::Texture,
    cpu: &CpuImage,
    format: wgpu::TextureFormat,
) -> Result<()> {
    let image: &image::DynamicImage = cpu.0.as_ref();
    let (width, height) = image.dimensions();
    let size = ImageSize::new_clamped(width, height);
    let mut write = |rows: &[u8], bytes_per_pixel: u32| {
        ctx.frame
            .write_texture(texture, rows, bytes_per_pixel * size.width(), size)
    };
    // Borrowed when the image already is in the texture's layout, converted
    // otherwise.
    match format {
        wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Rgba8UnormSrgb => match image {
            image::DynamicImage::ImageRgba8(rgba) => write(rgba.as_raw(), 4),
            _ => write(image.to_rgba8().as_raw(), 4),
        },
        wgpu::TextureFormat::Rgba32Float => match image {
            image::DynamicImage::ImageRgba32F(rgba) => {
                write(bytemuck::cast_slice(rgba.as_raw()), 16)
            }
            _ => write(bytemuck::cast_slice(image.to_rgba32f().as_raw()), 16),
        },
        _ => Err(unsupported_error!(
            "the texture format {format:?} cannot be converted from the CPU to the GPU yet"
        )),
    }
}

/// The texture of a mipmapped image of `size`: every level down to 1x1, and
/// what making them by rendering and copying into level 0 need.
fn mipmapped_spec(size: ImageSize, format: wgpu::TextureFormat) -> TextureSpec {
    TextureSpec {
        size,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::COPY_SRC,
        mip_level_count: max_mip_levels(size),
    }
}

/// The texture CPU pixels of `size` are uploaded into.
pub(crate) fn upload_spec(size: ImageSize, format: wgpu::TextureFormat) -> TextureSpec {
    TextureSpec {
        size,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            // A pass writing a copy of the upload copies it, rather than blitting it.
            | wgpu::TextureUsages::COPY_SRC,
        mip_level_count: 1,
    }
}

/// A single-level texture of `spec`'s size that `required` allows, plus the
/// usages a copy into it and a blit need where its format allows them
/// (`with_render_usage_where_supported`). In `spec`'s format it keeps `spec`'s usages;
/// in another, only those every image has, since the source's may not be
/// supported by the new format.
fn writable_spec(
    spec: TextureSpec,
    required: TextureRequirement,
    features: wgpu::Features,
) -> TextureSpec {
    let kept_usage = if spec.format == required.format {
        spec.usage
    } else {
        wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC
    };
    with_render_usage_where_supported(
        TextureSpec {
            format: required.format,
            usage: kept_usage | required.usage | wgpu::TextureUsages::COPY_DST,
            mip_level_count: 1,
            ..spec
        },
        features,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::gpu::cache_store::texture_bytes;

    fn red(key: u8) -> ImageData {
        ImageData::flat_color(Key::of(&key), 1., 0., 0., 1., ImageSize::new(4, 4).unwrap())
    }

    /// The upload is the key's, not the image's: within a frame, and once
    /// its key is asked for in a second step, in later ones from the store.
    #[test]
    fn two_images_of_one_key_upload_once() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let first_pull = uploads_in_pull(&runtime, &store, 1, &[red(1), red(1), red(2)]);
        assert_eq!(first_pull[0], first_pull[1]);
        assert_ne!(first_pull[0], first_pull[2]);
        let upload_key = red(1).upload_key();
        assert!(store.get(upload_key).is_none());
        uploads_in_pull(&runtime, &store, 2, &[red(1)]);
        let published = store.get(upload_key).unwrap();
        let third_pull = uploads_in_pull(&runtime, &store, 3, &[red(1)]);
        let Some(Data::Image(ImageData {
            content: ImageContent::Gpu(published),
            ..
        })) = published.outputs.first()
        else {
            panic!("an upload is published as a texture");
        };
        assert_eq!(**published, third_pull[0]);
    }

    /// The GPU's blitter and the CPU's filter give different pixels: one key
    /// never names both.
    #[test]
    fn a_resize_on_the_gpu_and_one_on_the_cpu_have_different_keys() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let behaviour = ResizeBehaviour {
            placement: ResizePlacement::Fit,
            filter: InterpolationFilter::Linear,
        };
        let half = ImageSize::new(2, 2).unwrap();
        in_frame(&runtime, &store, 1, |ctx| {
            let image = red(1);
            let on_the_cpu = image.resized(half, behaviour, ctx).unwrap();
            assert!(!on_the_cpu.is_made_on_gpu());
            image.to_gpu_texture(ctx).unwrap();
            let on_the_gpu = image.resized(half, behaviour, ctx).unwrap();
            assert!(on_the_gpu.is_made_on_gpu());
            assert_ne!(on_the_cpu.key(), on_the_gpu.key());
        });
    }

    /// A resize on the CPU keeps a float image's precision, rather than
    /// quantizing it to 8 bits.
    #[test]
    fn a_cpu_resize_keeps_float_precision() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let fine = image::Rgba32FImage::from_pixel(4, 4, image::Rgba([0.3, 0.6, 0.001, 1.]));
        let image = ImageData::from_cpu(
            Key::of(&1u8),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba32F(fine))),
            ColorSpace::LinearRgb,
        );
        let behaviour = ResizeBehaviour {
            placement: ResizePlacement::Fit,
            filter: InterpolationFilter::Nearest,
        };
        let resized = in_frame(&runtime, &store, 1, |ctx| {
            image
                .resized(ImageSize::new(2, 2).unwrap(), behaviour, ctx)
                .unwrap()
        });
        let ImageContent::Cpu(cpu) = &resized.content else {
            panic!("an image with no upload is resized on the CPU");
        };
        assert_eq!(cpu.0.to_rgba32f().get_pixel(0, 0).0, [0.3, 0.6, 0.001, 1.]);
    }

    /// A readback dropped before it is read leaves its buffer unmapped: the
    /// next readback, lent the same buffer, maps it again.
    #[test]
    fn a_readback_dropped_unread_leaves_its_buffer_reusable() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let image = storage_image(ctx);
            let mut abandoned = image.submit_readback(ctx).unwrap();
            let waker = std::task::Waker::noop();
            let _ = Pin::new(&mut abandoned).poll(&mut Context::from_waker(waker));
            let gpu = ctx.gpu.clone();
            let pixels = gpu
                .catch_errors("read back again", || {
                    drop(abandoned);
                    image.to_cpu_image_rgba8(ctx)
                })
                .unwrap()
                .unwrap();
            assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
        });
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
            let upload = image.to_gpu_texture(ctx).unwrap();
            let green = [0, 255, 0, 255].repeat(size.pixels_count() as usize);
            ctx.frame
                .write_texture(&upload, &green, 4 * size.width(), size)
                .unwrap();
            let written = image
                .into_writable(Key::of(&2u8), WriteMode::Update, render_target(), ctx)
                .unwrap();
            assert_ne!(*written.to_gpu_texture(ctx).unwrap(), *upload);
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
                .into_writable(Key::of(&2u8), WriteMode::Update, render_target(), ctx)
                .unwrap();
            let upload = later_reader.existing_upload(ctx).unwrap();
            assert_ne!(*written.to_gpu_texture(ctx).unwrap(), *upload);
        });
        assert_eq!(store.bytes_in_use().vram, 2 * texture_bytes(&spec));
    }

    /// Mipmapping gives the same pixels with the whole chain below them, and
    /// an image that has its chain is its own mipmapped image.
    #[test]
    fn a_mipmapped_image_has_every_level_and_the_same_pixels() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let image = red(1);
            let mipmapped = image.mipmapped(Key::of(&2u8), ctx).unwrap();
            let texture = mipmapped.to_gpu_texture(ctx).unwrap();
            assert_eq!(
                texture.mip_level_count(),
                max_mip_levels(image.size().unwrap())
            );
            let pixels = mipmapped.to_cpu_image_rgba8(ctx).unwrap();
            assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
            let again = mipmapped.mipmapped(Key::of(&3u8), ctx).unwrap();
            assert_eq!(*again.to_gpu_texture(ctx).unwrap(), *texture);

            // Already on the GPU, its pixels are copied into the chain.
            let on_the_gpu = storage_image(ctx);
            let mipmapped = on_the_gpu.mipmapped(Key::of(&4u8), ctx).unwrap();
            let texture = mipmapped.to_gpu_texture(ctx).unwrap();
            assert_eq!(
                texture.mip_level_count(),
                max_mip_levels(on_the_gpu.size().unwrap())
            );
            let pixels = mipmapped.to_cpu_image_rgba8(ctx).unwrap();
            assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
        });
    }

    /// Writing only level 0 would leave the levels below stale: a mipmapped
    /// image held alone is still copied to be written.
    #[test]
    fn a_mipmapped_image_is_not_written_in_place() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let mipmapped = red(1).mipmapped(Key::of(&2u8), ctx).unwrap();
            let texture = mipmapped.to_gpu_texture(ctx).unwrap();
            let written = mipmapped
                .into_writable(Key::of(&3u8), WriteMode::Update, render_target(), ctx)
                .unwrap();
            assert_ne!(*written.to_gpu_texture(ctx).unwrap(), *texture);
        });
    }

    /// A storage texture the writer holds alone is written in place.
    #[test]
    fn a_storage_texture_held_alone_is_written_in_place() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let image = storage_image(ctx);
            let texture = (*image.to_gpu_texture(ctx).unwrap()).clone();
            let written = image
                .into_writable(Key::of(&2u8), WriteMode::Update, storage_target(), ctx)
                .unwrap();
            assert_eq!(*written.to_gpu_texture(ctx).unwrap(), texture);
        });
    }

    /// A storage texture something else also holds is copied, and the copy
    /// holds its content.
    #[test]
    fn a_shared_storage_texture_is_copied() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let image = storage_image(ctx);
            let other_holder = image.clone();
            let written = image
                .into_writable(Key::of(&2u8), WriteMode::Update, storage_target(), ctx)
                .unwrap();
            let original = other_holder.to_gpu_texture(ctx).unwrap();
            assert_ne!(*written.to_gpu_texture(ctx).unwrap(), *original);
            let pixels = written.to_cpu_image_rgba8(ctx).unwrap();
            assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
        });
    }

    /// A shader declaring another format than the image's gets a copy in its
    /// format, converted through the blitter, even when the image is held
    /// alone.
    #[test]
    fn a_format_mismatch_copies_through_the_blitter() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let image = storage_image(ctx);
            let texture = (*image.to_gpu_texture(ctx).unwrap()).clone();
            let target = TextureRequirement {
                usage: wgpu::TextureUsages::STORAGE_BINDING,
                format: wgpu::TextureFormat::Rgba16Float,
            };
            let written = image
                .into_writable(Key::of(&2u8), WriteMode::Update, target, ctx)
                .unwrap();
            let written_texture = written.to_gpu_texture(ctx).unwrap();
            assert_ne!(*written_texture, texture);
            assert_eq!(written_texture.format(), wgpu::TextureFormat::Rgba16Float);
            let pixels = written.to_cpu_image_rgba8(ctx).unwrap();
            assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
        });
    }

    /// The blitter samples float and writes `vec4f`: a conversion to an
    /// integer format errs, and allocates nothing first.
    #[test]
    fn a_conversion_to_an_integer_format_is_refused_before_allocating() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let image = storage_image(ctx);
            let bytes_before = ctx.store.bytes_in_use().vram;
            let required = TextureRequirement {
                usage: wgpu::TextureUsages::STORAGE_BINDING,
                format: wgpu::TextureFormat::R32Uint,
            };
            assert!(
                image
                    .into_writable(Key::of(&2u8), WriteMode::Update, required, ctx)
                    .is_err()
            );
            assert_eq!(ctx.store.bytes_in_use().vram, bytes_before);
        });
    }

    #[test]
    fn only_a_lossy_conversion_warns() {
        use wgpu::TextureFormat::*;
        for (from, to) in [
            (Rgba16Float, Rgba8Unorm), // fewer bits, and float to normalized
            (Rgba32Float, Rgba16Float),
            (Rgba8Unorm, R8Unorm),
            (R32Float, R8Unorm),
        ] {
            assert!(
                narrowing_conversion(from, to).is_some(),
                "{from:?} to {to:?}"
            );
        }
        for (from, to) in [
            (Rgba8Unorm, Rgba8Unorm),
            (Rgba8UnormSrgb, Rgba8Unorm),
            (Rgba8Unorm, Rgba16Float),
            (Rgba16Float, Rgba32Float),
            (R8Unorm, Rgba8Unorm),
        ] {
            assert!(
                narrowing_conversion(from, to).is_none(),
                "{from:?} to {to:?}"
            );
        }
    }

    /// What a render pass writes an `Rgba8Unorm` image through.
    fn render_target() -> TextureRequirement {
        TextureRequirement {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: wgpu::TextureFormat::Rgba8Unorm,
        }
    }

    /// What a compute pass writes an `rgba8unorm` storage texture through.
    fn storage_target() -> TextureRequirement {
        TextureRequirement {
            usage: wgpu::TextureUsages::STORAGE_BINDING,
            format: wgpu::TextureFormat::Rgba8Unorm,
        }
    }

    /// A red image in a texture a compute pass can write, held alone.
    fn storage_image(ctx: &mut FrameContext<'_>) -> ImageData {
        let red = red(1);
        let base = upload_spec(red.size().unwrap(), wgpu::TextureFormat::Rgba8Unorm);
        let spec = TextureSpec {
            usage: base.usage | wgpu::TextureUsages::STORAGE_BINDING,
            ..base
        };
        let texture = ctx.acquire_texture(&spec).unwrap();
        let upload = red.to_gpu_texture(ctx).unwrap();
        ctx.frame.encoder().copy_texture_to_texture(
            upload.as_image_copy(),
            texture.as_image_copy(),
            wgpu::Extent3d {
                width: texture.width(),
                height: texture.height(),
                depth_or_array_layers: 1,
            },
        );
        ImageData::from_gpu(Key::of(&1u8), texture, ColorSpace::Srgb)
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
                .map(|image| (*image.to_gpu_texture(ctx).unwrap()).clone())
                .collect()
        })
    }

    /// `work` recorded in one frame of pull `pull`, a step of its own, then
    /// submitted.
    fn in_frame<T>(
        runtime: &Runtime,
        store: &CacheStore,
        pull: u64,
        work: impl FnOnce(&mut FrameContext<'_>) -> T,
    ) -> T {
        store.begin_step();
        store.begin_pull(PullId(pull));
        let gpu = runtime.gpu();
        let mut frame = FrameEncoder::with_new_belt(gpu.clone(), store.clone());
        let result = work(&mut FrameContext {
            gpu,
            store,
            frame: &mut frame,
        });
        frame.flush().unwrap();
        result
    }
}
