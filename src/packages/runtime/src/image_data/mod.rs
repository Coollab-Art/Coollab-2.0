mod copy;
mod format;
mod readback;
#[cfg(test)]
mod tests;
mod upload;

use copy::*;
pub use format::*;
pub use readback::*;
pub(crate) use upload::*;

use crate::counters::Counter;
use crate::prelude::*;
use image::GenericImageView;
use slots::prelude::Value;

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

/// `Alone` when the holder of `texture` may write it in place as
/// `required`: it holds it alone, its usage and format fit, and it has no
/// mip chain, whose levels a write would leave stale.
fn writable_holding(texture: &PooledTexture, required: TextureRequirement) -> Holding {
    if texture.spec().allows(required) && !texture.has_mip_chain() {
        texture.holding()
    } else {
        Holding::Shared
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

/// An image converted into another encoding (`ImageData::converted_to`,
/// `resampled`, `read_as`, `mipmapped`), and whether the conversion clamped
/// its colours into [0, 1].
#[derive(Debug, Clone)]
pub struct Converted {
    pub image: ImageData,
    pub clamp: ColorClamp,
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
        // In its own encoding, it loses nothing.
        Ok(self
            .resampled(
                target_size,
                settings,
                &self.encoding,
                ColorLosses::default(),
                key,
                ctx,
            )?
            .image)
    }

    /// The image at `target_size`, placed and filtered as `settings` say, in
    /// `target`'s encoding, what it can't hold lost as `losses` says, under
    /// `key`. Filtered as its type wants
    /// (`TexelConversion::through_filtering`); on the GPU, a CPU image
    /// uploaded first.
    pub fn resampled(
        &self,
        target_size: ImageSize,
        settings: ResizeBehaviour,
        target: &Encoding,
        losses: ColorLosses,
        key: Key,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Converted> {
        let source_size = self.size()?;
        if source_size == target_size {
            return self.converted_to(target, losses, key, ctx);
        }
        let conversion = TexelConversion::through_filtering(&self.encoding, target, losses)?;
        ctx.frame.count(Counter::Resizes);
        Ok(Converted {
            image: self.blitted(target_size, settings, target, conversion, key, ctx)?,
            clamp: conversion.clamp(),
        })
    }

    /// The image in `target`'s encoding, what it can't hold lost as `losses`
    /// says, each pixel read as `reading` says (a wire's remap, a
    /// luminance), at `fitted`'s size, placed and filtered as it says, or at
    /// its own, under `key`. Never itself: even in `target`, its pixels
    /// change.
    pub fn read_as(
        &self,
        target: &Encoding,
        losses: ColorLosses,
        reading: TexelReading,
        fitted: Option<(ImageSize, ResizeBehaviour)>,
        key: Key,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Converted> {
        let conversion = TexelConversion::with_reading(&self.encoding, target, losses, reading)?;
        let (target_size, settings) = match fitted {
            Some(fitted) => fitted,
            None => (
                self.size()?,
                ResizeBehaviour {
                    placement: ResizePlacement::Stretch,
                    filter: InterpolationFilter::Nearest,
                },
            ),
        };
        Ok(Converted {
            image: self.blitted(target_size, settings, target, conversion, key, ctx)?,
            clamp: conversion.clamp(),
        })
    }

    /// The image blitted into a texture of `target_size` in `target`'s
    /// encoding, placed and filtered as `settings` say, its texels converted
    /// as `conversion` says.
    fn blitted(
        &self,
        target_size: ImageSize,
        settings: ResizeBehaviour,
        target: &Encoding,
        conversion: TexelConversion,
        key: Key,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        let source_size = self.size()?;
        let format = texture_format_of(target)?;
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
                ColorLosses::default(),
                ctx,
            )?
            .image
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
        let cpu = match self.content {
            ImageContent::Gpu(texture) => {
                let holding = writable_holding(&texture, required);
                let written = ctx.reuse_or((texture, holding), |shared, ctx| match mode {
                    WriteMode::Update => copied(&shared, required, ctx),
                    WriteMode::Overwrite => ctx.acquire_texture(&writable_spec(
                        shared.spec(),
                        required,
                        ctx.gpu.device.features(),
                    )),
                })?;
                return Ok(ImageData::from_gpu(key, written, self.encoding));
            }
            ImageContent::Cpu(ref cpu) => cpu,
        };
        match mode {
            // A CPU image the op holds alone is uploaded straight into the
            // texture written, keeping no upload.
            WriteMode::Update
                if cpu.is_uniquely_held()
                    && required.format == texture_format_of(&self.encoding)?
                    && self.existing_upload(ctx).is_none() =>
            {
                ctx.frame.count(Counter::InPlaceWrites);
                self.uploaded_into_writable(cpu, key, required, ctx)
            }
            WriteMode::Update => {
                let upload = self.to_gpu_texture(ctx)?;
                Ok(ImageData::from_gpu(
                    key,
                    copied(&upload, required, ctx)?,
                    self.encoding,
                ))
            }
            WriteMode::Overwrite => {
                let fresh = ctx.acquire_texture(&self.cpu_writable_spec(required, ctx)?)?;
                Ok(ImageData::from_gpu(key, fresh, self.encoding))
            }
        }
    }

    /// The image as a texture fitting `required`, as `bindable_texture` gives
    /// it, this handle given up; and whether the caller now holds that
    /// texture alone, and so may write it or reuse its memory, or shares it
    /// and may only read it. A mipmapped texture is always shared, since a
    /// write would leave its levels stale; an upload too, since the store
    /// keeps it under its key; a copy into `required.format` is the
    /// caller's alone. Only the caller knows whether it writes it, so it
    /// decides through `FrameContext::reuse_or`. See
    /// `225-Ownership and In-Place Writes.md`.
    pub fn into_gpu_texture(
        self,
        required: TextureRequirement,
        ctx: &mut FrameContext<'_>,
    ) -> Result<(PooledTexture, Holding)> {
        let texture = match self.content {
            ImageContent::Gpu(texture) => texture,
            ImageContent::Cpu(_) => self.to_gpu_texture(ctx)?,
        };
        let texture = if texture.spec().allows(required) {
            texture
        } else {
            copied(&texture, required, ctx)?
        };
        // Asked once the handle it came from is gone.
        let holding = writable_holding(&texture, required);
        Ok((texture, holding))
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
    /// levels (`240-Mipmaps Where Read.md`). What `target` can't hold is
    /// lost as `losses` says, on level 0, and each level filtered as its
    /// type wants (`TexelConversion::through_filtering`). Without a chain
    /// when `target`'s format can't be rendered into, which the levels are
    /// made by.
    pub fn mipmapped(
        &self,
        key: Key,
        target: &Encoding,
        losses: ColorLosses,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Converted> {
        let format = texture_format_of(target)?;
        if !renders_as_float(format, ctx.gpu.device.features()) {
            let converted = self.converted_to(target, losses, key, ctx)?;
            return Ok(Converted {
                image: ImageData {
                    key,
                    ..converted.image
                },
                ..converted
            });
        }
        let is_in_target = self.encoding.holds_as(target);
        let mut clamp = ColorClamp::None;
        let destination = match &self.content {
            // A loaded file goes straight into the chain, with no upload beside it.
            ImageContent::Cpu(cpu) if is_in_target && self.existing_upload(ctx).is_none() => {
                upload_cpu_pixels(ctx, cpu, format, mipmapped_spec)?
            }
            _ => {
                let source = self.to_gpu_texture(ctx)?;
                if is_in_target && source.has_mip_chain() {
                    return Ok(Converted {
                        image: ImageData {
                            key,
                            ..self.clone()
                        },
                        clamp,
                    });
                }
                let size = source.spec().size;
                let destination = ctx.acquire_texture(&mipmapped_spec(size, format))?;
                if is_in_target {
                    copy_level_zero(&source, &destination, ctx)?;
                } else {
                    let conversion = TexelConversion::between(&self.encoding, target, losses)?;
                    clamp = conversion.clamp();
                    ctx.blit(
                        source.base_level_view(),
                        &destination,
                        BlitSettings {
                            conversion,
                            ..BlitSettings::exact_copy(size)
                        },
                    )?;
                }
                destination
            }
        };
        // Level 0 is in `target` already: nothing is left to lose.
        ctx.generate_mipmaps(
            &destination,
            TexelConversion::through_filtering(target, target, ColorLosses::default())?,
        )?;
        Ok(Converted {
            image: ImageData::from_gpu(key, destination, *target),
            clamp,
        })
    }

    /// The image in `target`'s encoding, under `key`: itself when its own
    /// already is, otherwise copied into a texture of that encoding,
    /// converted on the way, what `target` can't hold lost as `losses` says.
    pub fn converted_to(
        &self,
        target: &Encoding,
        losses: ColorLosses,
        key: Key,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Converted> {
        if self.encoding.holds_as(target) {
            return Ok(Converted {
                image: self.clone(),
                clamp: ColorClamp::None,
            });
        }
        let conversion = TexelConversion::between(&self.encoding, target, losses)?;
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
        Ok(Converted {
            image: ImageData::from_gpu(key, destination, *target),
            clamp: conversion.clamp(),
        })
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
}
