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
use crate::gpu::mip_level::unclamped_mip_level;
use crate::prelude::*;
use image::GenericImageView;
use runtime_derive::EnumDataType;
use slots::prelude::{ColorValue, Value};
use slots::{Backdrop, EnumValueBridge, Region2D, size_in_pixels};

/// An image: what identifies its pixels, how they are stored, and the one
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
    /// What its pixels mean and their format: its texture's, or the one its CPU pixels are
    /// uploaded in (`texture_format_of`).
    // TODO(Image) refuse a description no texture stores when the image is
    // made: `format` and `upload_key` would no longer fail, nor
    // `existing_upload` turn that failure into `None`.
    stored: Stored,
    /// The part of the scene frame its pixels span, and what it is outside it: what a function
    /// reading it at a point of the frame reads. Kept by every image made from it holding the
    /// same picture (`Self::derived`): converted, resized, mipmapped, written in place.
    span: ImageSpan,
}

/// The part of the scene frame an image spans, and what it is outside it: what its producer says,
/// which every function reading it reads at runtime, whatever the calls between them
/// (`328-Regions.md`).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct ImageSpan {
    /// `None` for the frame of its own size (`Region2D::frame_of`): its height spanning
    /// `[-1, 1]`, its width as its aspect makes it, as the image being rendered spans the frame.
    pub region: Option<Region2D>,
    pub outside: Outside,
    /// The opaque colour its alpha was composited over, which it shows past its region where it
    /// is `Outside::Transparent`; transparent there without one.
    pub backdrop: Option<Backdrop>,
}

impl ImageSpan {
    /// The region spanned by an image of `size`.
    pub fn region_of(&self, size: ImageSize) -> Region2D {
        (self.region).unwrap_or_else(|| Region2D::frame_of(size_in_pixels(size)))
    }

    /// The span of its image converted from `from` into `to`, losing its alpha as `losses` says:
    /// a transparent outside becomes what a transparent texel does, its backdrop.
    pub fn converted(self, from: &Encoding, to: &Encoding, losses: ColorLosses) -> Self {
        if from.has_alpha() && to.alpha() == Some(AlphaEncoding::Opaque) {
            Self {
                backdrop: Some(losses.alpha.backdrop()),
                ..self
            }
        } else {
            self
        }
    }

    /// The texel a shader reading its image, stored as `encoding`, loads past its region where it
    /// is `Outside::Transparent` (`OpReadImageSpan`): its backdrop in `encoding`, else zero.
    pub fn transparent_texel(&self, encoding: &Encoding) -> Result<[f32; 4]> {
        let Some(backdrop) = self.backdrop else {
            return Ok([0.; 4]);
        };
        let [red, green, blue] = backdrop.in_linear_light();
        let conversion = TexelConversion::between(
            &Encoding::linear_color(AlphaEncoding::Opaque),
            encoding,
            ColorLosses::default(),
        )?;
        Ok(conversion.applied_to([red, green, blue, 1.]))
    }
}

/// What an image is outside the part of the frame it spans: a property of its producer, never of
/// its reader, which cannot know whether it tiles.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, EnumValueBridge, EnumDataType)]
pub enum Outside {
    /// Nothing: every scene renders onto a transparent background.
    #[default]
    Transparent,
    /// Its copies, each the mirror of its neighbours, so any image tiles seamlessly.
    Mirror,
    /// Its copies, edge to edge.
    Repeat,
    /// Its border, smeared outward.
    Clamp,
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
    /// Whether anything else holds its pixels.
    fn holding(&self) -> Holding {
        if Arc::strong_count(&self.0) == 1 {
            Holding::Alone
        } else {
            Holding::Shared
        }
    }
}

impl std::fmt::Debug for CpuImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("CpuImage")
            .field(&format_args!("{}x{}", self.0.width(), self.0.height()))
            .finish()
    }
}

/// An image converted into another description (`ImageData::converted_to`,
/// `resampled`, `read_as`, `mipmapped`), and whether the conversion clamped
/// its colours into [0, 1].
#[derive(Debug, Clone)]
pub struct Converted {
    pub image: ImageData,
    pub clamp: ColorClamp,
}

impl ImageData {
    pub fn from_cpu(key: Key, image: CpuImage, stored: Stored, span: ImageSpan) -> Self {
        Self {
            key,
            content: ImageContent::Cpu(image),
            stored,
            span,
        }
    }

    /// A `size`-sized image of one colour, built on the CPU and uploaded by
    /// its first GPU reader, stored so it holds it: 8 bits, sRGB with
    /// straight alpha, for a colour in [0, 1], and as the value holds it
    /// (`Stored::COLOR_VALUE`, floats) for one past it, never clamped.
    // TODO(Perf) for large uniforms, clear a GPU texture to the color instead of
    // allocating + uploading a full CPU image.
    pub fn flat_color(key: Key, color: ColorValue, size: ImageSize, span: ImageSpan) -> Self {
        let channels = color.channels();
        let stored = Self::flat_color_storage(color);
        let image = if stored == Stored::SRGB_U8_STRAIGHT {
            let pixel = image::Rgba(channels.map(|channel| (channel * 255.).round() as u8));
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
                size.width(),
                size.height(),
                pixel,
            ))
        } else {
            image::DynamicImage::ImageRgba32F(image::Rgba32FImage::from_pixel(
                size.width(),
                size.height(),
                image::Rgba(channels),
            ))
        };
        Self::from_cpu(key, CpuImage(Arc::new(image)), stored, span)
    }

    /// A `size`-sized transparent image ([`Self::flat_color`]).
    pub fn transparent(key: Key, size: ImageSize) -> Self {
        Self::flat_color(key, ColorValue::TRANSPARENT, size, ImageSpan::default())
    }

    /// How `flat_color` stores `color`.
    pub fn flat_color_storage(color: ColorValue) -> Stored {
        if color
            .channels()
            .iter()
            .all(|channel| (0. ..=1.).contains(channel))
        {
            Stored::SRGB_U8_STRAIGHT
        } else {
            Stored::COLOR_VALUE
        }
    }

    /// A `size`-sized image of one `value`, stored as `stored` says, of its
    /// ValueType: a constant texture of a direction or of numbers (a flat normal
    /// map points straight out of its surface). A colour's is `flat_color`.
    pub fn flat(
        key: Key,
        value: &Value,
        stored: Stored,
        size: ImageSize,
        span: ImageSpan,
    ) -> Result<Self> {
        let texel = stored_texel(value, &stored.encoding())?;
        Ok(Self::from_cpu(
            key,
            CpuImage(Arc::new(image::DynamicImage::ImageRgba32F(
                image::Rgba32FImage::from_pixel(size.width(), size.height(), image::Rgba(texel)),
            ))),
            stored,
            span,
        ))
    }

    /// A `size`-sized image stored as `stored` says whose every texel stores zeros.
    pub fn blank(key: Key, stored: Stored, size: ImageSize, span: ImageSpan) -> Self {
        Self::from_cpu(
            key,
            CpuImage(Arc::new(image::DynamicImage::ImageRgba32F(
                image::Rgba32FImage::new(size.width(), size.height()),
            ))),
            stored,
            span,
        )
    }

    pub fn from_gpu(key: Key, texture: PooledTexture, stored: Stored, span: ImageSpan) -> Self {
        Self {
            key,
            content: ImageContent::Gpu(texture),
            stored,
            span,
        }
    }

    /// The same picture in another texture, `texture` stored as `stored` under `key`: what it
    /// spans of the frame kept.
    fn derived(&self, key: Key, texture: PooledTexture, stored: Stored) -> Self {
        Self::from_gpu(key, texture, stored, self.span)
    }

    /// Its span once converted into `target`, losing what `target` can't hold as `losses` says
    /// (`ImageSpan::converted`).
    fn span_converted_to(&self, target: &Stored, losses: ColorLosses) -> ImageSpan {
        (self.span).converted(&self.stored.encoding(), &target.encoding(), losses)
    }

    pub fn key(&self) -> Key {
        self.key
    }

    pub fn stored(&self) -> &Stored {
        &self.stored
    }

    pub fn span(&self) -> ImageSpan {
        self.span
    }

    /// The same pixels, spanning the frame as `span` says.
    pub fn with_span(self, span: ImageSpan) -> Self {
        Self { span, ..self }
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
    /// Filtered in linear premultiplied light, stored as it is.
    pub fn resized(
        &self,
        target_size: ImageSize,
        settings: ResizeBehaviour,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        let key = Key::of(&(self.key, target_size, settings));
        // Stored as it is, it loses nothing.
        Ok(self
            .resampled(
                target_size,
                settings,
                &self.stored,
                ColorLosses::default(),
                key,
                ctx,
            )?
            .image)
    }

    /// The image at `target_size`, placed and filtered as `settings` say, stored
    /// as `target`, what it can't hold lost as `losses` says, under
    /// `key`. Filtered as its type wants
    /// (`TexelConversion::through_filtering`); on the GPU, a CPU image
    /// uploaded first.
    pub fn resampled(
        &self,
        target_size: ImageSize,
        settings: ResizeBehaviour,
        target: &Stored,
        losses: ColorLosses,
        key: Key,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Converted> {
        let source_size = self.size()?;
        if source_size == target_size {
            return self.converted_to(target, losses, key, ctx);
        }
        let conversion = TexelConversion::through_filtering(
            &self.stored.encoding(),
            &target.encoding(),
            losses,
        )?;
        ctx.frame.count(Counter::Resizes);
        Ok(Converted {
            image: (self.blitted(target_size, settings, target, conversion, key, ctx)?)
                .with_span(self.span_converted_to(target, losses)),
            clamp: conversion.clamp(),
        })
    }

    /// The image blitted into a texture of `target_size` stored as `target`,
    /// placed and filtered as `settings` say, its texels converted
    /// as `conversion` says.
    fn blitted(
        &self,
        target_size: ImageSize,
        settings: ResizeBehaviour,
        target: &Stored,
        conversion: TexelConversion,
        key: Key,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        let source_size = self.size()?;
        let format = texture_format_of(target)?;
        let destination_rect = settings
            .placement
            .destination_rect(source_size.aspect_ratio(), Rect::from_size(target_size));
        // Shrinking to half or less with a Linear filter, the blit reads a coarser level of the
        // source (`blit.wgsl`).
        let shrinks_to_half_or_less = unclamped_mip_level((
            source_size.width() as f32 / destination_rect.w,
            source_size.height() as f32 / destination_rect.h,
        )) >= 1.0;
        // TODO(Image) we should instead be told how the data is about to be used, and try to generate it in the right format
        let source = if shrinks_to_half_or_less && settings.filter == InterpolationFilter::Linear {
            self.mipmapped(
                Key::of(&("mipmapped", self.key)),
                &self.stored,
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
        Ok(self.derived(key, destination, *target))
    }

    /// The image an op writes, as `required`, under `key`, the op's output
    /// key: the texture `into_gpu_texture` hands over, written in place when
    /// the op holds it alone or it was made for the op, otherwise a copy
    /// for `Update` or a fresh texture for `Overwrite`.
    pub fn into_writable(
        self,
        key: Key,
        mode: WriteMode,
        required: TextureRequirement,
        ctx: &mut FrameContext<'_>,
    ) -> Result<ImageData> {
        let (stored, span) = (self.stored, self.span);
        let taken = self.into_gpu_texture(mode, required, ctx)?;
        let written = ctx.reuse_or(taken, |shared, ctx| {
            written_instead(&shared, mode, required, ctx)
        })?;
        Ok(ImageData::from_gpu(key, written, stored, span))
    }

    /// The image as a texture fitting `required`, as `bindable_texture` gives
    /// it, handed over to the caller, this handle given up; `mode` is how
    /// the caller writes it, if it does (`Overwrite` keeps no content).
    /// `Fresh` when made for it: in `required.format`, a copy for `Update`,
    /// a texture keeping no content for `Overwrite`. `Shared` while
    /// another handle holds it, for an upload the store keeps, and for a
    /// mipmapped texture, whose levels a write would leave stale. See
    /// `225-Ownership and In-Place Writes.md`.
    pub fn into_gpu_texture(
        self,
        mode: WriteMode,
        required: TextureRequirement,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Taken<PooledTexture>> {
        let cpu = match self.content {
            ImageContent::Gpu(texture) => {
                return handed_over_texture(texture, mode, required, ctx);
            }
            ImageContent::Cpu(ref cpu) => cpu,
        };
        let format = self.cpu_pixels_texture_format()?;
        match mode {
            WriteMode::Overwrite => Ok(Taken::fresh(
                ctx.acquire_texture(&self.cpu_writable_spec(required, ctx)?)?,
            )),
            // Pixels nothing else holds are uploaded straight into the
            // texture written, keeping no upload: the caller's own.
            WriteMode::Update
                if cpu.holding() == Holding::Alone
                    && required.format == format
                    && self.existing_upload(ctx).is_none() =>
            {
                let texture = ctx.acquire_texture(&self.cpu_writable_spec(required, ctx)?)?;
                write_cpu_pixels(ctx, &texture, cpu, format)?;
                Ok(Taken::handed_over(texture))
            }
            WriteMode::Update => {
                handed_over_texture(self.to_gpu_texture(ctx)?, mode, required, ctx)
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

    /// The image stored as `target` with its whole mip chain, under
    /// `key`, for a reader that samples above level 0: no other texture has
    /// levels (`240-Mipmaps Where Read.md`). What `target` can't hold is
    /// lost as `losses` says, on level 0, and each level filtered as its
    /// type wants (`TexelConversion::through_filtering`). Without a chain
    /// when `target`'s format can't be rendered into, which the levels are
    /// made by.
    pub fn mipmapped(
        &self,
        key: Key,
        target: &Stored,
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
        let is_in_target = self.stored.holds_as(target);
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
                    let conversion = TexelConversion::between(
                        &self.stored.encoding(),
                        &target.encoding(),
                        losses,
                    )?;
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
            TexelConversion::through_filtering(
                &target.encoding(),
                &target.encoding(),
                ColorLosses::default(),
            )?,
        )?;
        Ok(Converted {
            image: (self.derived(key, destination, *target))
                .with_span(self.span_converted_to(target, losses)),
            clamp,
        })
    }

    /// The image stored as `target`, under `key`: itself when it already
    /// is, otherwise copied into a texture of that format, converted on the
    /// way, what `target` can't hold lost as `losses` says.
    pub fn converted_to(
        &self,
        target: &Stored,
        losses: ColorLosses,
        key: Key,
        ctx: &mut FrameContext<'_>,
    ) -> Result<Converted> {
        if self.stored.holds_as(target) {
            return Ok(Converted {
                image: self.clone(),
                clamp: ColorClamp::None,
            });
        }
        let conversion =
            TexelConversion::between(&self.stored.encoding(), &target.encoding(), losses)?;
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
            image: (self.derived(key, destination, *target))
                .with_span(self.span_converted_to(target, losses)),
            clamp: conversion.clamp(),
        })
    }

    /// The format of its texture: its own, or the one its pixels are
    /// uploaded in.
    pub fn texture_format(&self) -> Result<wgpu::TextureFormat> {
        match &self.content {
            ImageContent::Gpu(texture) => Ok(texture.format()),
            ImageContent::Cpu(_) => self.cpu_pixels_texture_format(),
        }
    }

    /// The format its CPU pixels are uploaded in: its description's.
    fn cpu_pixels_texture_format(&self) -> Result<wgpu::TextureFormat> {
        texture_format_of(&self.stored)
    }

    /// The texture a pass writes the image into as `required` when it is on
    /// the CPU.
    fn cpu_writable_spec(
        &self,
        required: TextureRequirement,
        ctx: &FrameContext<'_>,
    ) -> Result<TextureSpec> {
        Ok(writable_spec(
            upload_spec(self.size()?, self.cpu_pixels_texture_format()?),
            required,
            ctx.gpu.device.features(),
        ))
    }

    /// The image as a texture: its own, or its pixels uploaded in its
    /// description's format (`texture_format_of`) - once for every image of its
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
        let texture = upload_cpu_pixels(ctx, cpu, self.cpu_pixels_texture_format()?, upload_spec)?;
        ctx.keep_twin(
            self.upload_key()?,
            Data::Image(self.derived(self.key, texture.clone(), self.stored)),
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
        Ok(Key::of(&(self.key, self.cpu_pixels_texture_format()?)))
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

/// `texture` handed over to a caller writing it as `mode`, as `required`:
/// `Fresh` when it does not fit, made for the caller (`written_instead`).
fn handed_over_texture(
    texture: PooledTexture,
    mode: WriteMode,
    required: TextureRequirement,
    ctx: &mut FrameContext<'_>,
) -> Result<Taken<PooledTexture>> {
    if !texture.spec().allows(required) {
        return Ok(Taken::fresh(written_instead(
            &texture, mode, required, ctx,
        )?));
    }
    let fits = !texture.has_mip_chain();
    Ok(Taken::handed_over(texture).requiring(fits))
}

/// What a caller writing `source` as `mode` writes instead, when it cannot
/// write `source` itself, as `required`: a copy of it for `Update`, a fresh
/// texture for `Overwrite`, which keeps no content.
fn written_instead(
    source: &PooledTexture,
    mode: WriteMode,
    required: TextureRequirement,
    ctx: &mut FrameContext<'_>,
) -> Result<PooledTexture> {
    match mode {
        WriteMode::Update => copied(source, required, ctx),
        WriteMode::Overwrite => ctx.acquire_texture(&writable_spec(
            source.spec(),
            required,
            ctx.gpu.device.features(),
        )),
    }
}
