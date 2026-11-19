use crate::counters::Counter;
use crate::gpu::frame_encoder::padded_bytes_per_row;
use crate::gpu::readback::{PendingReadback, ReadbackMapping, acquire_readback_buffer};
use crate::prelude::*;
use image::GenericImageView;
use slots::prelude::Value;

/// The texture format an image of `encoding` is stored in, which its type
/// picks the channels of: four for a colour, a direction, a position or a
/// `Vector4`, one for a number. An sRGB colour stays raw in unorm bytes,
/// never in an `*Srgb` format that sampling would decode: a reader wanting
/// linear light gets a conversion (`59-Surface Color Space Handling.md`).
/// Errs for an encoding no texture stores: a width no format has, a kind no
/// image holds.
pub fn texture_format_of(encoding: &Encoding) -> Result<wgpu::TextureFormat> {
    use slots::{DepthWidth, DirectionStorage, FloatWidth, NormalizedWidth};
    use wgpu::TextureFormat;
    let four_channels = |width: NormalizedWidth| match width {
        NormalizedWidth::U8 => Some(TextureFormat::Rgba8Unorm),
        NormalizedWidth::U16 => Some(TextureFormat::Rgba16Unorm),
        NormalizedWidth::F16 => Some(TextureFormat::Rgba16Float),
        NormalizedWidth::F32 => Some(TextureFormat::Rgba32Float),
        NormalizedWidth::F64 => None,
    };
    let four_floats = |width: FloatWidth| match width {
        FloatWidth::F16 => Some(TextureFormat::Rgba16Float),
        FloatWidth::F32 => Some(TextureFormat::Rgba32Float),
        FloatWidth::F64 => None,
    };
    let format = match encoding {
        // A linear colour in 8 bits would band: `Encoding::color` refuses it.
        Encoding::SdrColor {
            width: NormalizedWidth::U8,
            space: ColorSpace::LinearSrgb,
            ..
        } => None,
        Encoding::SdrColor { width, .. } => four_channels(*width),
        Encoding::Color { width, .. } | Encoding::Vector4(width) => four_floats(*width),
        Encoding::Direction3D { storage, .. } => match storage {
            DirectionStorage::Mapped(width) => four_channels(*width),
            DirectionStorage::Float(width) => four_floats(*width),
        },
        Encoding::Position3D { width, .. } => four_floats(*width),
        Encoding::Normalized(NormalizedWidth::U8) => Some(TextureFormat::R8Unorm),
        Encoding::Normalized(NormalizedWidth::U16) => Some(TextureFormat::R16Unorm),
        Encoding::Normalized(NormalizedWidth::F16) | Encoding::Number(FloatWidth::F16) => {
            Some(TextureFormat::R16Float)
        }
        Encoding::Normalized(NormalizedWidth::F32) | Encoding::Number(FloatWidth::F32) => {
            Some(TextureFormat::R32Float)
        }
        Encoding::Depth(DepthWidth::U16) => Some(TextureFormat::Depth16Unorm),
        Encoding::Depth(DepthWidth::F32) => Some(TextureFormat::Depth32Float),
        _ => None,
    };
    format.ok_or_else(|| unsupported_error!("an image whose pixels are stored as {encoding:?}"))
}

/// What a texture of `format` holds when its maker declares no more: a
/// storage texture reflected from a shader, an ISF pass's target. A
/// four-channel format is taken as a colour, the display values a shader
/// writes - sRGB with straight alpha - and a one-channel one as numbers: a
/// maker writing anything else (a direction, a position) declares it.
pub fn encoding_of_format(format: wgpu::TextureFormat) -> Result<Encoding> {
    use wgpu::TextureFormat;
    let srgb = |width| Encoding::Color {
        width,
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Straight,
    };
    Ok(match format {
        TextureFormat::Rgba8Unorm => Encoding::SRGB_U8_STRAIGHT,
        TextureFormat::Rgba16Float => srgb(FloatWidth::F16),
        TextureFormat::Rgba32Float => srgb(FloatWidth::F32),
        TextureFormat::R8Unorm => Encoding::Normalized(NormalizedWidth::U8),
        TextureFormat::R16Float => Encoding::Number(FloatWidth::F16),
        TextureFormat::R32Float => Encoding::Number(FloatWidth::F32),
        TextureFormat::Depth16Unorm => Encoding::Depth(DepthWidth::U16),
        TextureFormat::Depth32Float | TextureFormat::Depth32FloatStencil8 => {
            Encoding::Depth(DepthWidth::F32)
        }
        format => {
            return Err(unsupported_error!("an image stored as {format:?}"));
        }
    })
}

/// An image: what identifies its pixels, their encoding, and the one
/// representation it was made as - pixels on the CPU, or a texture. Its
/// upload to the GPU and its readback to the CPU, when needed, are store
/// entries keyed by its key and format, shared by every image of that key and
/// dropped on their own.
/// See `221-ImageData as a Handle.md`.
#[derive(Clone, Debug)]
pub struct ImageData {
    /// Two images of one key hold the same pixels. An op's output takes its
    /// op's (`GpuContext::output_key`); an image made from another derives
    /// one from what it was made from.
    key: Key,
    content: ImageContent,
    /// What its pixels mean. How they are stored is its texture's format, or
    /// `texture_format_of(encoding)` for CPU pixels.
    // TODO(Image) refuse an encoding no texture stores when the image is
    // made, and keep its format: `format` and `upload_key` would no longer
    // fail, nor `existing_upload` turn that failure into `None`.
    encoding: Encoding,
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
    pub fn from_cpu(key: Key, image: CpuImage, encoding: Encoding) -> Self {
        Self {
            key,
            content: ImageContent::Cpu(image),
            encoding,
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
            Encoding::SRGB_U8_STRAIGHT,
        )
    }

    /// A `size`-sized image of one `value`, stored in `encoding`, of its
    /// kind: a constant texture of a direction or of numbers (a flat normal
    /// map points straight out of its surface). A colour's is `flat_color`.
    pub fn flat(key: Key, value: &Value, encoding: Encoding, size: ImageSize) -> Result<Self> {
        let texel = stored_texel(value, &encoding)?;
        Ok(Self::from_cpu(
            key,
            CpuImage(Arc::new(image::DynamicImage::ImageRgba32F(
                image::Rgba32FImage::from_pixel(size.width(), size.height(), image::Rgba(texel)),
            ))),
            encoding,
        ))
    }

    /// A `size`-sized image in `encoding` whose every texel stores zeros.
    pub fn blank(key: Key, encoding: Encoding, size: ImageSize) -> Self {
        Self::from_cpu(
            key,
            CpuImage(Arc::new(image::DynamicImage::ImageRgba32F(
                image::Rgba32FImage::new(size.width(), size.height()),
            ))),
            encoding,
        )
    }

    pub fn from_gpu(key: Key, texture: PooledTexture, encoding: Encoding) -> Self {
        Self {
            key,
            content: ImageContent::Gpu(texture),
            encoding,
        }
    }

    pub fn key(&self) -> Key {
        self.key
    }

    pub fn encoding(&self) -> &Encoding {
        &self.encoding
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

    /// On the GPU, uploading a CPU image first - straight into its mip chain
    /// when a linear filter shrinks it; itself when already at `target_size`.
    /// Filtered in linear premultiplied light, in its own encoding.
    pub fn resized(
        &self,
        target_size: ImageSize,
        settings: ResizeBehaviour,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        let key = Key::of(&(self.key, target_size, settings));
        // In its own encoding, it keeps its alpha.
        self.resampled(
            target_size,
            settings,
            &self.encoding,
            AlphaRemoval::default(),
            key,
            ctx,
        )
    }

    /// The image at `target_size`, placed and filtered as `settings` say, in
    /// `target`'s encoding, its alpha removed as `alpha_removal` says where
    /// `target` has none, under `key`: only converted when already at that
    /// size (`converted_to`); otherwise decoded, filtered as its type wants -
    /// a colour in linear premultiplied light - and encoded in one blit, on
    /// the GPU, uploading a CPU image first - straight into its mip chain
    /// when a linear filter shrinks it.
    pub fn resampled(
        &self,
        target_size: ImageSize,
        settings: ResizeBehaviour,
        target: &Encoding,
        alpha_removal: AlphaRemoval,
        key: Key,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        let source_size = self.size()?;
        if source_size == target_size {
            return self.converted_to(target, alpha_removal, key, ctx);
        }
        let conversion = TexelConversion::filtering(&self.encoding, target, alpha_removal)?;
        let format = texture_format_of(target)?;
        ctx.frame.count(Counter::Resizes);
        let destination_rect = settings
            .placement
            .destination_rect(source_size.aspect_ratio(), Rect::from_size(target_size));
        // Shrinking with a Linear filter, the blit reads the source's levels
        // (`blit.wgsl`).
        let shrinks = target_size.width() < source_size.width()
            || target_size.height() < source_size.height();
        // TODO(Image) we should instead be told how the data is about to be used, and try to generate it in the right format
        let source = if shrinks && settings.filter == InterpolationFilter::Linear {
            self.mipmapped(
                Key::of(&("mipmapped", self.key)),
                &self.encoding,
                AlphaRemoval::default(),
                ctx,
            )?
            .to_gpu_texture(ctx)?
        } else {
            self.to_gpu_texture(ctx)?
        };
        // In another format, only the usages every image has: the source's
        // may not be supported.
        let kept_usage = if format == source.format() {
            source.usage()
        } else {
            wgpu::TextureUsages::COPY_SRC
        };
        let destination = ctx.acquire_texture(&TextureSpec {
            size: target_size,
            format,
            usage: kept_usage
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            mip_level_count: 1,
        })?;
        ctx.blit(
            source.whole_view(),
            &destination,
            BlitSettings {
                destination_rect,
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                filter: settings.filter.to_wgpu(),
                conversion,
            },
        )?;
        Ok(ImageData::from_gpu(key, destination, *target))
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
                self.encoding,
            )),
            // A CPU image the op holds alone is uploaded straight into the
            // texture written, keeping no upload.
            (ImageContent::Cpu(cpu), WriteMode::Update)
                if cpu.is_uniquely_held()
                    && required.format == texture_format_of(&self.encoding)?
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
                    self.encoding,
                ))
            }
            (ImageContent::Gpu(texture), WriteMode::Overwrite) => {
                let fresh = ctx.acquire_texture(&writable_spec(
                    texture.spec(),
                    required,
                    ctx.gpu.device.features(),
                ))?;
                Ok(ImageData::from_gpu(key, fresh, self.encoding))
            }
            (ImageContent::Cpu(_), WriteMode::Overwrite) => {
                let fresh = ctx.acquire_texture(&self.cpu_writable_spec(required, ctx)?)?;
                Ok(ImageData::from_gpu(key, fresh, self.encoding))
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

    /// The image in `target`'s encoding with its whole mip chain, under
    /// `key`, for a reader that samples above level 0: no other texture has
    /// levels (`240-Mipmaps Where Read.md`). Level 0 is converted into
    /// `target` on its way into the chain, its alpha removed as
    /// `alpha_removal` says where `target` has none, and each smaller level filtered
    /// from the one above as the type wants (`TexelConversion::filtering`) - a
    /// colour in linear premultiplied light (one without alpha
    /// unpremultiplied), a direction averaged then renormalised, plain
    /// numbers averaged - then stored in `target`, in one
    /// pass per level. Only converted when `target`'s format can't be
    /// rendered into (the levels are made by rendering `vec4f`); itself when
    /// it already has its chain in `target`.
    pub fn mipmapped(
        &self,
        key: Key,
        target: &Encoding,
        alpha_removal: AlphaRemoval,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        let format = texture_format_of(target)?;
        if !renders_as_float(format, ctx.gpu.device.features()) {
            return Ok(ImageData {
                key,
                ..self.converted_to(target, alpha_removal, key, ctx)?
            });
        }
        let is_in_target = self.encoding.holds_as(target);
        let destination = match &self.content {
            // A loaded file goes straight into the chain, with no upload beside it.
            ImageContent::Cpu(cpu) if is_in_target && self.existing_upload(ctx).is_none() => {
                upload_cpu_pixels(ctx, cpu, format, mipmapped_spec)?
            }
            _ => {
                let source = self.to_gpu_texture(ctx)?;
                if is_in_target && source.has_mip_chain() {
                    return Ok(ImageData {
                        key,
                        ..self.clone()
                    });
                }
                let size = source.spec().size;
                let destination = ctx.acquire_texture(&mipmapped_spec(size, format))?;
                if is_in_target {
                    copy_level_zero(&source, &destination, ctx)?;
                } else {
                    ctx.blit(
                        source.base_level_view(),
                        &destination,
                        BlitSettings {
                            conversion: TexelConversion::between(
                                &self.encoding,
                                target,
                                alpha_removal,
                            )?,
                            ..BlitSettings::exact_copy(size)
                        },
                    )?;
                }
                destination
            }
        };
        // Level 0 is in `target` already: no alpha is left to remove.
        ctx.generate_mipmaps(
            &destination,
            TexelConversion::filtering(target, target, AlphaRemoval::default())?,
        )?;
        Ok(ImageData::from_gpu(key, destination, *target))
    }

    /// The image in `target`'s encoding, under `key`: itself when its own
    /// already is, otherwise copied into a texture of that encoding,
    /// converted on the way, its alpha removed as `alpha_removal` says where
    /// `target` has none.
    pub fn converted_to(
        &self,
        target: &Encoding,
        alpha_removal: AlphaRemoval,
        key: Key,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        if self.encoding.holds_as(target) {
            return Ok(self.clone());
        }
        let conversion = TexelConversion::between(&self.encoding, target, alpha_removal)?;
        let source = self.to_gpu_texture(ctx)?;
        let destination = ctx.acquire_texture(&TextureSpec {
            size: source.spec().size,
            format: texture_format_of(target)?,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            mip_level_count: 1,
        })?;
        ctx.blit(
            source.base_level_view(),
            &destination,
            BlitSettings {
                conversion,
                ..BlitSettings::exact_copy(source.spec().size)
            },
        )?;
        Ok(ImageData::from_gpu(key, destination, *target))
    }

    /// The format of its texture: its own, or the one its pixels are
    /// uploaded in.
    pub fn format(&self) -> Result<wgpu::TextureFormat> {
        match &self.content {
            ImageContent::Gpu(texture) => Ok(texture.format()),
            ImageContent::Cpu(_) => texture_format_of(&self.encoding),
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
        write_cpu_pixels(ctx, &texture, cpu, texture_format_of(&self.encoding)?)?;
        Ok(ImageData::from_gpu(key, texture, self.encoding))
    }

    /// The texture a pass writes the image into as `required` when it is on
    /// the CPU.
    fn cpu_writable_spec(
        &self,
        required: TextureRequirement,
        ctx: &FrameContext<'_>,
    ) -> Result<TextureSpec> {
        Ok(writable_spec(
            upload_spec(self.size()?, texture_format_of(&self.encoding)?),
            required,
            ctx.gpu.device.features(),
        ))
    }

    /// The image as a texture: its own, or its pixels uploaded in its
    /// encoding's format (`texture_format_of`) - once for every image of its
    /// key, kept in the store when its key is asked for again in a later
    /// step.
    pub fn to_gpu_texture(&self, ctx: &mut FrameContext<'_>) -> Result<PooledTexture> {
        let cpu = match &self.content {
            ImageContent::Gpu(texture) => return Ok(texture.clone()),
            ImageContent::Cpu(cpu) => cpu,
        };
        if let Some(texture) = self.existing_upload(ctx) {
            return Ok(texture);
        }
        let texture = upload_cpu_pixels(ctx, cpu, texture_format_of(&self.encoding)?, upload_spec)?;
        ctx.keep_twin(
            self.upload_key()?,
            Data::Image(ImageData::from_gpu(
                self.key,
                texture.clone(),
                self.encoding,
            )),
        );
        Ok(texture)
    }

    /// The upload of its pixels, by this frame or an earlier one.
    fn existing_upload(&self, ctx: &FrameContext<'_>) -> Option<PooledTexture> {
        match ctx.find_twin(self.upload_key().ok()?)? {
            Data::Image(ImageData {
                content: ImageContent::Gpu(texture),
                ..
            }) => Some(texture),
            _ => None,
        }
    }

    /// What the upload of its pixels is kept under.
    fn upload_key(&self) -> Result<Key> {
        Ok(Key::of(&(self.key, texture_format_of(&self.encoding)?)))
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

    /// Its pixels as RGBA8 on the CPU: read back from the store when an
    /// earlier readback of its key was, otherwise the frame recorded so far
    /// submitted with a readback, without waiting for it - which enables
    /// pipelined readback: submit for frame N, wait for frame N-1. The
    /// pixels read back are kept in the store under its key and the format
    /// read, for the next readback of its key, once its key is asked for in
    /// a second step (`PendingReadback`).
    pub fn submit_readback(&self, ctx: &mut FrameContext<'_>) -> Result<PendingImageReadback> {
        let size = self.size()?;
        let readback_key = self.readback_key();
        let (read_before, asked) = ctx.find_twin_and_record_ask(readback_key);
        if let Some(Data::Bytes(BytesData(pixels))) = read_before {
            return Ok(PendingImageReadback::ready(ReadbackData { pixels, size }));
        }
        let gpu_texture = self.to_gpu_texture(ctx)?; // TODO(Image) we can probably query a specific format, and then the readback would expect that specific format and not need to convert (but might still need to copy to a texture that has COPY_SRC flag, or we always add COPY_SRC to all textures if it doesn't have much of a cost (though we are trading runtime perf for speed of export which might not be a smart tradeoff))
        Ok(PendingImageReadback::in_flight(
            submit_gpu_readback(ctx, &gpu_texture)?,
            move |bytes| {
                Ok(ReadbackData {
                    pixels: Arc::new(rows_without_padding(bytes, size)?),
                    size,
                })
            },
            |read_back| Data::Bytes(BytesData(read_back.pixels.clone())),
            ctx.store.clone(),
            readback_key,
            asked,
        ))
    }

    /// What the readback of its pixels as RGBA8 is kept under.
    fn readback_key(&self) -> Key {
        Key::of(&(self.key, "cpu", wgpu::TextureFormat::Rgba8Unorm))
    }
}

/// An image's readback, not yet on the CPU.
pub type PendingImageReadback = PendingReadback<ReadbackData>;

/// Raw RGBA8 pixel data downloaded from the GPU.
pub struct ReadbackData {
    /// Shared with the store's entry, when it keeps them for the next
    /// readback of their key. A `Vec` rather than a slice: an image takes
    /// its pixels as one, without a copy while nothing else holds them -
    /// the common case, a key read back once not being kept.
    pub pixels: Arc<Vec<u8>>,
    pub size: ImageSize,
}

impl ReadbackData {
    /// Copies the pixels only while the store still shares them.
    pub fn into_rgba_image(self) -> Result<image::RgbaImage> {
        let pixels = Arc::unwrap_or_clone(self.pixels);
        image::RgbaImage::from_raw(self.size.width(), self.size.height(), pixels)
            .internal_context("making an image of the pixels read back from the GPU")
    }
}

/// The pixels of `size` in `bytes`, whose rows are padded for the copy.
fn rows_without_padding(bytes: &[u8], size: ImageSize) -> Result<Vec<u8>> {
    let (unpadded_bytes_per_row, padded_bytes_per_row) = readback_bytes_per_row(size);
    let mut pixels = Vec::with_capacity(size.pixels_count() as usize * 4);
    for row in bytes.chunks_exact(padded_bytes_per_row as usize) {
        pixels.extend_from_slice(
            row.get(..unpadded_bytes_per_row as usize)
                .internal_context("a padded row is shorter than the pixels it holds")?,
        );
    }
    Ok(pixels)
}

/// Records a copy of `texture` as RGBA8 into a buffer the CPU can map, and
/// submits the frame: the one explicit mid-pull submit, since the CPU can
/// only map what was submitted.
fn submit_gpu_readback(
    ctx: &mut FrameContext<'_>,
    texture: &PooledTexture,
) -> Result<ReadbackMapping> {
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
    let size_in_bytes = u64::from(padded_bytes_per_row) * u64::from(size.height());
    let buffer = acquire_readback_buffer(ctx, size_in_bytes)?;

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

    Ok(ReadbackMapping::new(
        buffer,
        ctx.gpu.device.clone(),
        size_in_bytes,
    ))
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
) -> Result<()> {
    if let Some(warning) = narrowing_conversion(image.format()?, format) {
        ctx.warn(warning.context(doing()));
    }
    Ok(())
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

/// The four channels a texel of `encoding` holding `value` stores, before
/// its format narrows them: a direction mapped into [0, 1] where its storage
/// is, a number in the first channel.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a texel holds f32 at most: its format narrows it further"
)]
fn stored_texel(value: &Value, encoding: &Encoding) -> Result<[f32; 4]> {
    use slots::DirectionStorage;
    use slots::prelude::{Direction3DValue, NormalizedValue, NumberValue, Vector4Value};
    Ok(match (value, encoding) {
        (
            Value::Direction3D(Direction3DValue(direction)),
            Encoding::Direction3D { storage, .. },
        ) => {
            let direction = direction.as_vec3();
            let stored = match storage {
                DirectionStorage::Float(_) => direction,
                DirectionStorage::Mapped(_) => direction * 0.5 + 0.5,
            };
            [stored.x, stored.y, stored.z, 1.]
        }
        (Value::Normalized(NormalizedValue(number)), Encoding::Normalized(_))
        | (Value::Number(NumberValue(number)), Encoding::Number(_)) => [*number as f32, 0., 0., 1.],
        (Value::Vector4(Vector4Value(vector)), Encoding::Vector4(_)) => vector.as_vec4().to_array(),
        (value, encoding) => {
            return Err(unsupported_error!(
                "a flat image of {value:?} stored as {encoding:?}"
            ));
        }
    })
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
        wgpu::TextureFormat::Rgba16Float => {
            let halves: Vec<half::f16> = match image {
                // Straight from 16 bits, with no 32-bit copy in between.
                image::DynamicImage::ImageRgba16(rgba) => rgba
                    .as_raw()
                    .iter()
                    .map(|&value| half::f16::from_f32(f32::from(value) / f32::from(u16::MAX)))
                    .collect(),
                _ => image
                    .to_rgba32f()
                    .as_raw()
                    .iter()
                    .map(|&value| half::f16::from_f32(value))
                    .collect(),
            };
            write(bytemuck::cast_slice(&halves), 8)
        }
        wgpu::TextureFormat::Rgba32Float => match image {
            image::DynamicImage::ImageRgba32F(rgba) => {
                write(bytemuck::cast_slice(rgba.as_raw()), 16)
            }
            _ => write(bytemuck::cast_slice(image.to_rgba32f().as_raw()), 16),
        },
        // A one-channel texture keeps the image's first channel: what an
        // occlusion map stores in its red.
        wgpu::TextureFormat::R8Unorm => match image {
            image::DynamicImage::ImageLuma8(luma) => write(luma.as_raw(), 1),
            _ => {
                let reds: Vec<u8> = image
                    .to_rgba8()
                    .as_raw()
                    .iter()
                    .step_by(4)
                    .copied()
                    .collect();
                write(&reds, 1)
            }
        },
        wgpu::TextureFormat::R16Float => {
            let reds: Vec<half::f16> = image
                .to_rgba32f()
                .as_raw()
                .iter()
                .step_by(4)
                .map(|&value| half::f16::from_f32(value))
                .collect();
            write(bytemuck::cast_slice(&reds), 2)
        }
        wgpu::TextureFormat::R32Float => {
            let reds: Vec<f32> = image
                .to_rgba32f()
                .as_raw()
                .iter()
                .step_by(4)
                .copied()
                .collect();
            write(bytemuck::cast_slice(&reds), 4)
        }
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
    use crate::graph::in_frame;
    use slots::DirectionStorage;
    use std::future::Future;
    use std::pin::Pin;
    use std::task::Context;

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
        let upload_key = red(1).upload_key().unwrap();
        assert!(store.get(upload_key).is_none());
        uploads_in_pull(&runtime, &store, 2, &[red(1)]);
        let published = store.get(upload_key).unwrap();
        let third_pull = uploads_in_pull(&runtime, &store, 3, &[red(1)]);
        let Some(Some(Data::Image(ImageData {
            content: ImageContent::Gpu(published),
            ..
        }))) = published.outputs.first()
        else {
            panic!("an upload is published as a texture");
        };
        assert_eq!(**published, third_pull[0]);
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

    /// A readback is kept as an upload is: a key read back in one step alone
    /// is not kept; asked for again in a later step, it is read back once
    /// more and kept, and every later readback of its key is the store's.
    #[test]
    fn an_image_read_back_in_a_second_step_is_kept() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let image = in_frame(&runtime, &store, 1, storage_image);
        let readbacks = || store.counters().snapshot().get(Counter::Readbacks);
        let read_back = |pull| {
            let pixels = in_frame(&runtime, &store, pull, |ctx| {
                image.to_cpu_image_rgba8(ctx).unwrap()
            });
            assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
        };
        read_back(2);
        assert!(!store.holds(image.readback_key()));
        read_back(3);
        assert_eq!(readbacks(), 2);
        assert!(store.holds(image.readback_key()));
        read_back(4);
        read_back(5);
        assert_eq!(readbacks(), 2);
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

    /// An image already in the encoding asked for is itself; another is
    /// converted, here premultiplied: half-transparent red keeps half its red.
    #[test]
    fn an_image_is_converted_only_to_an_encoding_it_is_not_in() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let premultiplied = Encoding::SRGB_U8_PREMULTIPLIED;
        in_frame(&runtime, &store, 1, |ctx| {
            let image = ImageData::flat_color(
                Key::of(&1u8),
                1.,
                0.,
                0.,
                0.5,
                ImageSize::new(4, 4).unwrap(),
            );
            let same = image
                .converted_to(
                    &Encoding::SRGB_U8_STRAIGHT,
                    AlphaRemoval::default(),
                    Key::of(&2u8),
                    ctx,
                )
                .unwrap();
            assert_eq!(same.key(), image.key());
            let converted = image
                .converted_to(&premultiplied, AlphaRemoval::default(), Key::of(&3u8), ctx)
                .unwrap();
            assert_eq!(converted.encoding(), &premultiplied);
            let [red, _, _, alpha] = converted.to_cpu_image_rgba8(ctx).unwrap().get_pixel(0, 0).0;
            assert_eq!(alpha, 127);
            assert!(red.abs_diff(alpha) <= 1);
        });
    }

    /// Shrunk, a black and white sRGB image averages the light its pixels
    /// emit (linear 0.5, sRGB 188), not their sRGB values (128), through its
    /// mip chain and the blit alike; at its own size, it is only converted.
    #[test]
    fn an_image_is_resampled_in_linear_light() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let pixels = image::RgbaImage::from_fn(4, 2, |x, _| {
            let value = if x % 2 == 0 { 0 } else { 255 };
            image::Rgba([value, value, value, 255])
        });
        let image = ImageData::from_cpu(
            Key::of(&1u8),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(pixels))),
            Encoding::SRGB_U8_STRAIGHT,
        );
        let stretched = ResizeBehaviour {
            placement: ResizePlacement::Stretch,
            filter: InterpolationFilter::Linear,
        };
        in_frame(&runtime, &store, 1, |ctx| {
            let shrunk = image
                .resampled(
                    ImageSize::new(1, 1).unwrap(),
                    stretched,
                    &Encoding::SRGB_U8_PREMULTIPLIED,
                    AlphaRemoval::default(),
                    Key::of(&2u8),
                    ctx,
                )
                .unwrap();
            let [red, _, _, _] = shrunk.to_cpu_image_rgba8(ctx).unwrap().get_pixel(0, 0).0;
            assert!(red.abs_diff(188) <= 2, "{red}");

            let before = ctx.store.counters().snapshot();
            let same_size = image
                .resampled(
                    ImageSize::new(4, 2).unwrap(),
                    stretched,
                    &Encoding::SRGB_U8_PREMULTIPLIED,
                    AlphaRemoval::default(),
                    Key::of(&3u8),
                    ctx,
                )
                .unwrap();
            assert_eq!(same_size.encoding(), &Encoding::SRGB_U8_PREMULTIPLIED);
            let since = ctx.store.counters().snapshot().since(&before);
            assert_eq!(since.get(Counter::Resizes), 0);
        });
    }

    /// A 16-bit image is uploaded in halves, and reads back as its values.
    #[test]
    fn a_16_bit_image_is_uploaded_in_halves() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let halves = Encoding::SdrColor {
            width: NormalizedWidth::F16,
            space: ColorSpace::Srgb,
            alpha: AlphaEncoding::Straight,
        };
        let pixels = image::ImageBuffer::from_pixel(2, 2, image::Rgba([65535u16, 32896, 0, 65535]));
        let image = ImageData::from_cpu(
            Key::of(&1u8),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba16(pixels))),
            halves,
        );
        in_frame(&runtime, &store, 1, |ctx| {
            assert_eq!(
                image.to_gpu_texture(ctx).unwrap().format(),
                wgpu::TextureFormat::Rgba16Float
            );
            let bytes = image
                .converted_to(
                    &Encoding::SRGB_U8_STRAIGHT,
                    AlphaRemoval::default(),
                    Key::of(&2u8),
                    ctx,
                )
                .unwrap()
                .to_cpu_image_rgba8(ctx)
                .unwrap();
            assert_eq!(bytes.get_pixel(0, 0).0, [255, 128, 0, 255]);
        });
    }

    /// Mipmapping gives the same pixels with the whole chain below them, and
    /// an image that has its chain is its own mipmapped image.
    #[test]
    fn a_mipmapped_image_has_every_level_and_the_same_pixels() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let image = red(1);
            let mipmapped = image
                .mipmapped(
                    Key::of(&2u8),
                    &Encoding::SRGB_U8_STRAIGHT,
                    AlphaRemoval::default(),
                    ctx,
                )
                .unwrap();
            let texture = mipmapped.to_gpu_texture(ctx).unwrap();
            assert_eq!(
                texture.mip_level_count(),
                max_mip_levels(image.size().unwrap())
            );
            let pixels = mipmapped.to_cpu_image_rgba8(ctx).unwrap();
            assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
            let again = mipmapped
                .mipmapped(
                    Key::of(&3u8),
                    &Encoding::SRGB_U8_STRAIGHT,
                    AlphaRemoval::default(),
                    ctx,
                )
                .unwrap();
            assert_eq!(*again.to_gpu_texture(ctx).unwrap(), *texture);

            // Already on the GPU, its pixels are copied into the chain.
            let on_the_gpu = storage_image(ctx);
            let mipmapped = on_the_gpu
                .mipmapped(
                    Key::of(&4u8),
                    &Encoding::SRGB_U8_STRAIGHT,
                    AlphaRemoval::default(),
                    ctx,
                )
                .unwrap();
            let texture = mipmapped.to_gpu_texture(ctx).unwrap();
            assert_eq!(
                texture.mip_level_count(),
                max_mip_levels(on_the_gpu.size().unwrap())
            );
            let pixels = mipmapped.to_cpu_image_rgba8(ctx).unwrap();
            assert_eq!(pixels.get_pixel(0, 0).0, [255, 0, 0, 255]);
        });
    }

    /// A normal map stored mapped into 8 bits is unmapped and renormalised
    /// into floats: +x stays +x, and (1, 1, 0) comes out of unit length
    /// (0.707 each, read back as 180) rather than as it is stored (255).
    #[test]
    fn a_normal_map_is_converted_from_its_mapped_storage() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let pixels =
            image::RgbaImage::from_vec(2, 1, vec![255, 128, 128, 255, 255, 255, 128, 255]).unwrap();
        let image = ImageData::from_cpu(
            Key::of(&1u8),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(pixels))),
            tangent_directions(DirectionStorage::Mapped(NormalizedWidth::U8)),
        );
        in_frame(&runtime, &store, 1, |ctx| {
            let converted = image
                .converted_to(
                    &tangent_directions(DirectionStorage::Float(FloatWidth::F16)),
                    AlphaRemoval::default(),
                    Key::of(&2u8),
                    ctx,
                )
                .unwrap();
            let bytes = converted.to_cpu_image_rgba8(ctx).unwrap();
            let [x, y, z, _] = bytes.get_pixel(0, 0).0;
            assert_eq!(x, 255);
            assert!(y <= 2 && z <= 2, "{y} {z}");
            let [x, y, _, _] = bytes.get_pixel(1, 0).0;
            assert!(x.abs_diff(180) <= 2 && y.abs_diff(180) <= 2, "{x} {y}");
        });
    }

    /// A level of directions averages them, then renormalises: +x and +y
    /// give (0.707, 0.707, 0), stored mapped as 218, not their plain mean
    /// (191).
    #[test]
    fn a_mip_level_of_directions_is_renormalised() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let mapped = tangent_directions(DirectionStorage::Mapped(NormalizedWidth::U8));
        let pixels =
            image::RgbaImage::from_vec(2, 1, vec![255, 128, 128, 255, 128, 255, 128, 255]).unwrap();
        let image = ImageData::from_cpu(
            Key::of(&1u8),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(pixels))),
            mapped,
        );
        in_frame(&runtime, &store, 1, |ctx| {
            let mipmapped = image
                .mipmapped(Key::of(&2u8), &mapped, AlphaRemoval::default(), ctx)
                .unwrap();
            let [x, y, z, _] = level_one_pixel(&mipmapped, ctx);
            assert!(x.abs_diff(218) <= 2 && y.abs_diff(218) <= 2, "{x} {y}");
            assert!(z.abs_diff(128) <= 1, "{z}");
        });
    }

    /// A level of colours averages the light its pixels emit: black and
    /// white give linear 0.5, sRGB 188, not their sRGB mean (128).
    #[test]
    fn a_mip_level_of_colours_is_filtered_in_linear_light() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let pixels =
            image::RgbaImage::from_vec(2, 1, vec![0, 0, 0, 255, 255, 255, 255, 255]).unwrap();
        let image = ImageData::from_cpu(
            Key::of(&1u8),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(pixels))),
            Encoding::SRGB_U8_STRAIGHT,
        );
        in_frame(&runtime, &store, 1, |ctx| {
            let mipmapped = image
                .mipmapped(
                    Key::of(&2u8),
                    &Encoding::SRGB_U8_STRAIGHT,
                    AlphaRemoval::default(),
                    ctx,
                )
                .unwrap();
            let [red, _, _, alpha] = level_one_pixel(&mipmapped, ctx);
            assert!(red.abs_diff(188) <= 2, "{red}");
            assert_eq!(alpha, 255);
        });
    }

    /// Red where alpha is 0 beside opaque black, as an opaque material's
    /// base colour holds it.
    fn red_hidden_beside_black() -> ImageData {
        rgba8_image(vec![255, 0, 0, 0, 0, 0, 0, 255], Encoding::SRGB_U8_STRAIGHT)
    }

    fn rgba8_image(pixels: Vec<u8>, encoding: Encoding) -> ImageData {
        let width = u32::try_from(pixels.len() / 4).unwrap();
        let pixels = image::RgbaImage::from_vec(width, 1, pixels).unwrap();
        ImageData::from_cpu(
            Key::of(&1u8),
            CpuImage(Arc::new(image::DynamicImage::ImageRgba8(pixels))),
            encoding,
        )
    }

    fn srgb_u8_opaque() -> Encoding {
        Encoding::SdrColor {
            width: NormalizedWidth::U8,
            space: ColorSpace::Srgb,
            alpha: AlphaEncoding::Opaque,
        }
    }

    /// The two pixels of `image` once its alpha is removed as `alpha_removal`
    /// says.
    fn without_alpha(image: ImageData, alpha_removal: AlphaRemoval) -> [[u8; 4]; 2] {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let mut pixels = [[0; 4]; 2];
        in_frame(&runtime, &store, 1, |ctx| {
            let opaque = image
                .converted_to(&srgb_u8_opaque(), alpha_removal, Key::of(&2u8), ctx)
                .unwrap();
            let cpu = opaque.to_cpu_image_rgba8(ctx).unwrap();
            pixels = [cpu.get_pixel(0, 0).0, cpu.get_pixel(1, 0).0];
        });
        pixels
    }

    /// By default a colour loses its alpha as it shows over black, whether
    /// held straight or premultiplied: half-transparent red emits half the
    /// light, linear 0.5, sRGB 188; transparent red is black.
    #[test]
    fn removing_alpha_composites_over_black_by_default() {
        let composited = [[188, 0, 0, 255], [0, 0, 0, 255]];
        let straight = rgba8_image(
            vec![255, 0, 0, 128, 255, 0, 0, 0],
            Encoding::SRGB_U8_STRAIGHT,
        );
        assert_eq!(without_alpha(straight, AlphaRemoval::default()), composited);
        let premultiplied = rgba8_image(
            vec![128, 0, 0, 128, 0, 0, 0, 0],
            Encoding::SRGB_U8_PREMULTIPLIED,
        );
        assert_eq!(
            without_alpha(premultiplied, AlphaRemoval::default()),
            composited
        );
    }

    /// Dropping a straight alpha keeps the colour where alpha was 0.
    #[test]
    fn dropping_alpha_keeps_the_straight_colour() {
        let [hidden_red, black] = without_alpha(red_hidden_beside_black(), AlphaRemoval::Drop);
        assert_eq!(hidden_red, [255, 0, 0, 255]);
        assert_eq!(black, [0, 0, 0, 255]);
    }

    /// A level of colours whose alpha is dropped averages them as they are:
    /// the red alpha hid is half the light, not premultiplied away into
    /// black.
    #[test]
    fn a_mip_level_without_alpha_averages_plainly() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let mipmapped = red_hidden_beside_black()
                .mipmapped(Key::of(&2u8), &srgb_u8_opaque(), AlphaRemoval::Drop, ctx)
                .unwrap();
            let [red, green, _, alpha] = level_one_pixel(&mipmapped, ctx);
            assert!(red.abs_diff(188) <= 2, "{red}");
            assert_eq!(green, 0);
            assert_eq!(alpha, 255);
        });
    }

    /// An image mipmapped into another encoding converts its level 0 on the
    /// way: one chain, in the encoding its reader accepts.
    #[test]
    fn a_mipmapped_image_is_in_its_target_encoding() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let linear = Encoding::SdrColor {
            width: NormalizedWidth::F16,
            space: ColorSpace::LinearSrgb,
            alpha: AlphaEncoding::Premultiplied,
        };
        in_frame(&runtime, &store, 1, |ctx| {
            let mipmapped = red(1)
                .mipmapped(Key::of(&2u8), &linear, AlphaRemoval::default(), ctx)
                .unwrap();
            assert_eq!(mipmapped.encoding(), &linear);
            let texture = mipmapped.to_gpu_texture(ctx).unwrap();
            assert_eq!(texture.format(), wgpu::TextureFormat::Rgba16Float);
            assert!(texture.has_mip_chain());
        });
    }

    fn tangent_directions(storage: DirectionStorage) -> Encoding {
        Encoding::Direction3D {
            storage,
            space: slots::CoordinateSpace::Tangent,
        }
    }

    /// The one pixel of level 1 of a 2x1 mipmapped image, as stored, read
    /// back as RGBA8.
    fn level_one_pixel(mipmapped: &ImageData, ctx: &mut FrameContext<'_>) -> [u8; 4] {
        let texture = mipmapped.to_gpu_texture(ctx).unwrap();
        let copy = ctx
            .acquire_texture(&TextureSpec {
                size: ImageSize::ONE_PIXEL,
                format: texture.format(),
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                mip_level_count: 1,
            })
            .unwrap();
        ctx.blit(
            texture.higher_level_views().first().unwrap(),
            &copy,
            BlitSettings::exact_copy(ImageSize::ONE_PIXEL),
        )
        .unwrap();
        ImageData::from_gpu(Key::of(&"level one"), copy, *mipmapped.encoding())
            .to_cpu_image_rgba8(ctx)
            .unwrap()
            .get_pixel(0, 0)
            .0
    }

    /// Writing only level 0 would leave the levels below stale: a mipmapped
    /// image held alone is still copied to be written.
    #[test]
    fn a_mipmapped_image_is_not_written_in_place() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        in_frame(&runtime, &store, 1, |ctx| {
            let mipmapped = red(1)
                .mipmapped(
                    Key::of(&2u8),
                    &Encoding::SRGB_U8_STRAIGHT,
                    AlphaRemoval::default(),
                    ctx,
                )
                .unwrap();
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
        ImageData::from_gpu(Key::of(&1u8), texture, Encoding::SRGB_U8_STRAIGHT)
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
}
