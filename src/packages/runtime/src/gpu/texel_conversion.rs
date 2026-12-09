use crate::gpu::shader_module::create_shader_module;
use crate::operations::aces_fitted;
use slots::{
    Affine, AlphaEncoding, AlphaRemoval, Backdrop, ColorLosses, ColorSpaceId, ColorToNumber,
    DirectionRemap, Encoding, REC_709_LUMINANCE_WEIGHTS, REFERENCE_WHITE_IN_NITS, RadianceToColor,
    RadianceUnit, ResolvedFit, ResolvedValueConversion, Rounding, SubtypeReading, ValueType,
    ValueTypeStep, WireReading, linear_srgb_from_oklab, oklab_from_linear_srgb, oklab_from_oklch,
    oklch_from_oklab, srgb_channel_from_linear, srgb_channel_to_linear,
};
use std::sync::LazyLock;
use strum::IntoEnumIterator;
use utils::Clamped;
use utils::{Result, internal_error, unsupported_error, user_error};

/// What a blit, or a mip level's generation, does to texels: `per_texel`
/// to each texel it reads, then `after_filtering` to the value it filters
/// from them, which it also converts as `value_conversion` says, in linear
/// straight light. A texel is a colour, a direction or plain numbers, each
/// filtered as its type wants. See `254-Encodings as Contracts.md`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TexelConversion {
    pub per_texel: TexelSteps,
    pub after_filtering: TexelSteps,
    /// What a colour is composited over (`TexelSteps::composite`).
    pub backdrop: Backdrop,
    pub value_conversion: TexelValueConversion,
}

/// Whether a conversion clamps a colour's channels into [0, 1], losing
/// what passed 1 (`TexelSteps::clamp_into_range`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorClamp {
    None,
    IntoRange,
}

impl TexelConversion {
    /// Whether it clamps a colour into [0, 1], before or after filtering.
    pub fn clamp(&self) -> ColorClamp {
        if self.per_texel.clamp_into_range || self.after_filtering.clamp_into_range {
            ColorClamp::IntoRange
        } else {
            ColorClamp::None
        }
    }

    /// From texels encoded as `from` to texels encoded as `to`, each
    /// converted on its own, what `to` can't hold lost as `losses` says:
    /// what a copy of the same size needs.
    pub fn between(from: &Encoding, to: &Encoding, losses: ColorLosses) -> Result<Self> {
        // Composited in linear premultiplied light, where a colour is
        // filtered: one set of steps can't both reach it and leave it.
        if is_composited_into(from, to, losses.alpha) {
            return Self::through_filtering(from, to, losses);
        }
        Ok(Self {
            per_texel: TexelSteps::between(from, to, losses)?,
            ..Self::default()
        })
    }

    /// From texels encoded as `from` to texels encoded as `to`, filtered in
    /// between as their type wants (`filtered_in`), what `to` can't hold
    /// lost as `losses` says once filtered: what a resampling and a mip
    /// level need.
    pub fn through_filtering(from: &Encoding, to: &Encoding, losses: ColorLosses) -> Result<Self> {
        let filtered_in = filtered_in(from, to, losses.alpha);
        Ok(Self {
            per_texel: TexelSteps::between(from, &filtered_in, losses)?,
            after_filtering: TexelSteps::between(&filtered_in, to, losses)?,
            backdrop: match losses.alpha {
                AlphaRemoval::CompositeOver(backdrop) => backdrop,
                AlphaRemoval::Drop => Backdrop::BLACK,
            },
            value_conversion: TexelValueConversion::default(),
        })
    }

    /// [`Self::through_filtering`], each filtered texel then converted as
    /// `value_conversion` says (a remap, a lightness), in linear straight
    /// light: a premultiplied one is unpremultiplied around it.
    pub fn with_value_conversion(
        from: &Encoding,
        to: &Encoding,
        losses: ColorLosses,
        value_conversion: TexelValueConversion,
    ) -> Result<Self> {
        // A number read as a grey is a level of Oklab lightness, which the
        // value conversion turns into the linear light of its grey.
        let grey_source = Encoding::linear_color(AlphaEncoding::Opaque);
        let from = match value_conversion.value_type_step {
            Some(PixelValueTypeStep::Grey) => &grey_source,
            Some(
                PixelValueTypeStep::Lightness
                | PixelValueTypeStep::Average
                | PixelValueTypeStep::Remap(_)
                | PixelValueTypeStep::Round(_),
            )
            | None => from,
        };
        let mut conversion = Self::through_filtering(from, to, losses)?;
        let filtered = filtered_in(from, to, losses.alpha);
        if filtered.alpha() == Some(AlphaEncoding::Premultiplied)
            && !is_composited_into(from, to, losses.alpha)
        {
            conversion
                .after_filtering
                .unpremultiply
                .get_or_insert(Unpremultiply::Plainly);
            conversion.after_filtering.premultiply |=
                to.alpha() == Some(AlphaEncoding::Premultiplied);
        }
        conversion.value_conversion = value_conversion;
        Ok(conversion)
    }

    /// `per_texel`'s flags, then `after_filtering`'s, as the shaders read them
    /// (`texel_conversion.wgsl`).
    pub(crate) fn flags(self) -> [u32; 2] {
        [self.per_texel.flags(), self.after_filtering.flags()]
    }

    /// What `texel_conversion.wgsl`'s `TexelParams` holds.
    pub(crate) fn params(self) -> TexelParams {
        let [red, green, blue] = self.backdrop.in_linear_light();
        TexelParams {
            backdrop: [red, green, blue, 1.],
            value_type_step: self.value_conversion.value_type_step_params(),
            fit: self.value_conversion.fit_params(),
            value_conversion_flags: self.value_conversion.flags(),
            _padding: [0; 3],
        }
    }

    /// `texel` converted on the CPU as a copy's shader converts it, nothing
    /// filtered between its two sets of steps: one value, a buffer's
    /// element. Unsupported with a value conversion, which only an image's
    /// conversion has.
    pub fn applied_to(&self, texel: [f32; 4]) -> Result<[f32; 4]> {
        self.verify_no_value_conversion()?;
        let backdrop = self.backdrop.in_linear_light();
        Ok(self
            .after_filtering
            .applied_to(self.per_texel.applied_to(texel, backdrop), backdrop))
    }

    /// The WGSL converting the `vec4<f32>` `texel` as [`Self::applied_to`]
    /// does, calling the functions of [`encoding_conversion_wgsl`] its steps
    /// take, and nothing for a conversion taking none: for a value whose
    /// conversion is known when its shader is written.
    pub fn wgsl_applied_to(&self, texel: &str) -> Result<String> {
        self.verify_no_value_conversion()?;
        let [red, green, blue] = self.backdrop.in_linear_light();
        let backdrop = format!("vec3<f32>({red:?}, {green:?}, {blue:?})");
        Ok(self
            .after_filtering
            .wgsl_applied_to(&self.per_texel.wgsl_applied_to(texel, &backdrop), &backdrop))
    }

    /// Its flags, as [`converted_by_flags_wgsl`]'s function reads them: for a value whose
    /// conversion is known only at runtime, picked among several by the encoding it is in then.
    /// Unsupported with a value conversion, or a backdrop other than black.
    pub fn flags_for_a_value(&self) -> Result<[u32; 2]> {
        self.verify_no_value_conversion()?;
        if self.backdrop != Backdrop::BLACK {
            return Err(unsupported_error!(
                "compositing a value known only at runtime over {:?}",
                self.backdrop
            ));
        }
        Ok(self.flags())
    }

    fn verify_no_value_conversion(&self) -> Result<()> {
        if self.value_conversion != TexelValueConversion::default() {
            return Err(unsupported_error!(
                "converting a value by {:?} outside an image's conversion",
                self.value_conversion
            ));
        }
        Ok(())
    }
}

/// How a filtered texel's value is converted, in linear straight light,
/// before it is encoded: a wire's resolved value conversion
/// (`slots::ResolvedValueConversion`), per pixel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TexelValueConversion {
    pub value_type_step: Option<PixelValueTypeStep>,
    pub fit: Option<ResolvedFit>,
}

/// What a ValueType step does to a pixel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PixelValueTypeStep {
    /// A number read as a grey: its first channel the Oklab lightness of an opaque grey.
    Grey,
    /// A colour read as its Oklab lightness.
    Lightness,
    Average,
    Remap(Affine),
    Round(Rounding),
}

/// The flags of a [`TexelValueConversion`], each the bit at its discriminant, which the shaders
/// know by its name: a ValueType step's, then a fit's.
#[derive(Clone, Copy, strum::EnumIter, strum::IntoStaticStr)]
#[strum(serialize_all = "SCREAMING_SNAKE_CASE")]
enum ValueConversionFlag {
    ValueTypeGrey,
    ValueTypeLightness,
    ValueTypeAverage,
    ValueTypeAffine,
    ValueTypeRound,
    ValueTypeFloor,
    ValueTypeCeil,
    FitClamp,
    FitWrap,
    FitAffine,
}

impl TexelValueConversion {
    /// What an image encoded as `from` is converted by, per pixel, into one encoded as `to`. Errs
    /// on a ValueType step no image is converted by.
    pub fn new(
        value_conversion: &ResolvedValueConversion,
        from: &Encoding,
        to: &Encoding,
    ) -> Result<Self> {
        let value_type_step = match &value_conversion.value_type_step {
            Some(step) => pixel_value_type_step(step, from, to)?,
            None => None,
        };
        Ok(Self {
            value_type_step,
            fit: value_conversion.fit,
        })
    }

    fn flags(self) -> u32 {
        let value_type_step = self.value_type_step.map(|step| match step {
            PixelValueTypeStep::Grey => ValueConversionFlag::ValueTypeGrey,
            PixelValueTypeStep::Lightness => ValueConversionFlag::ValueTypeLightness,
            PixelValueTypeStep::Average => ValueConversionFlag::ValueTypeAverage,
            PixelValueTypeStep::Remap(_) => ValueConversionFlag::ValueTypeAffine,
            PixelValueTypeStep::Round(Rounding::Round) => ValueConversionFlag::ValueTypeRound,
            PixelValueTypeStep::Round(Rounding::Floor) => ValueConversionFlag::ValueTypeFloor,
            PixelValueTypeStep::Round(Rounding::Ceil) => ValueConversionFlag::ValueTypeCeil,
        });
        let fit = self.fit.map(|fit| match fit {
            ResolvedFit::Clamp { .. } => ValueConversionFlag::FitClamp,
            ResolvedFit::Wrap { .. } => ValueConversionFlag::FitWrap,
            ResolvedFit::Remap(_) => ValueConversionFlag::FitAffine,
        });
        [value_type_step, fit]
            .into_iter()
            .flatten()
            .fold(0, |flags, flag| flags | 1 << flag as u32)
    }

    /// `VALUE_TYPE_AFFINE`'s scale and offset.
    fn value_type_step_params(self) -> [f32; 4] {
        match self.value_type_step {
            Some(PixelValueTypeStep::Remap(affine)) => affine_params(affine),
            Some(
                PixelValueTypeStep::Grey
                | PixelValueTypeStep::Lightness
                | PixelValueTypeStep::Average
                | PixelValueTypeStep::Round(_),
            )
            | None => [0.; 4],
        }
    }

    /// `FIT_CLAMP`'s bounds, `FIT_WRAP`'s start and period, or
    /// `FIT_AFFINE`'s scale and offset.
    fn fit_params(self) -> [f32; 4] {
        match self.fit {
            Some(ResolvedFit::Clamp { min, max }) => [min.0 as f32, max.0 as f32, 0., 0.],
            Some(ResolvedFit::Wrap { start, period }) => [start.0 as f32, period.0 as f32, 0., 0.],
            Some(ResolvedFit::Remap(affine)) => affine_params(affine),
            None => [0.; 4],
        }
    }
}

fn affine_params(affine: Affine) -> [f32; 4] {
    [affine.scale.0 as f32, affine.offset.0 as f32, 0., 0.]
}

/// What `step` does to each pixel of an image encoded as `from` converted into one encoded as
/// `to`: nothing where only its type changes (a `Color` read as `Radiance` is decoded by its
/// encoding conversion). Errs on a step no image is converted by, and on `Radiance` shown as a
/// `Color`, which a conversion's `ColorLosses` carry.
fn pixel_value_type_step(
    step: &ValueTypeStep,
    from: &Encoding,
    to: &Encoding,
) -> Result<Option<PixelValueTypeStep>> {
    Ok(match step {
        ValueTypeStep::Subtype => match from.value_type().subtype_reading(to.value_type()) {
            Some(SubtypeReading::Kept) => None,
            Some(SubtypeReading::Grey) => Some(PixelValueTypeStep::Grey),
            // TODO(Conversions) an image of opacities into colours, white at each pixel's alpha:
            // a step writing the alpha, which `apply_value_conversion` cannot yet.
            Some(SubtypeReading::WhiteAtAlpha) => {
                return Err(unsupported_error!(
                    "converting an image of opacities into colours"
                ));
            }
            None => {
                return Err(internal_error!(
                    "an image of {:?} converted as a subtype into one of {:?}",
                    from.value_type(),
                    to.value_type()
                ));
            }
        },
        ValueTypeStep::ShaderStorage => {
            return Err(internal_error!(
                "an image is never stored as another ValueType"
            ));
        }
        ValueTypeStep::EnumPosition(_) => {
            return Err(internal_error!("no image holds enums"));
        }
        ValueTypeStep::Relabel | ValueTypeStep::NumberAsLength => None,
        ValueTypeStep::Remap(affine) => Some(PixelValueTypeStep::Remap(*affine)),
        // TODO(Functions) a stored shape drawn per texel, its antialiasing as wide as a texel.
        ValueTypeStep::Drawn => {
            return Err(unsupported_error!("drawing a shape stored in an image").fix(
                "wire the shape straight into what draws it, not through a node storing it in an image",
            ));
        }
        ValueTypeStep::Reading(reading) => match reading {
            WireReading::NumberToInteger(rounding) => Some(PixelValueTypeStep::Round(*rounding)),
            WireReading::PercentageToNumber(_) | WireReading::PercentageToPercentage(_) => {
                return Err(internal_error!(
                    "a percentage's reading left unresolved (`WireReading::resolved_step`)"
                ));
            }
            WireReading::RadianceToColor(_) => {
                return Err(internal_error!(
                    "`Radiance` shown as a `Color` by an image's value conversion, not its `ColorLosses`"
                ));
            }
            WireReading::ColorToNumber(ColorToNumber::Lightness) => Some(PixelValueTypeStep::Lightness),
            WireReading::ColorToNumber(ColorToNumber::Average) => Some(PixelValueTypeStep::Average),
            WireReading::DurationToNumber(_)
            | WireReading::NumberToDuration(_)
            | WireReading::TimePointToNumber(_)
            | WireReading::FrequencyToNumber(_)
            | WireReading::Size2DToImageSize(_)
            // No image holds bools yet.
            | WireReading::BoolToNumber
            | WireReading::NumberToBool(_) => {
                return Err(unsupported_error!("converting an image by {reading:?}"));
            }
        },
    })
}

/// Matches `TexelParams` in `texel_conversion.wgsl` (uniform layout: three
/// `vec4<f32>` and a `u32`, padded to a 16-byte multiple).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct TexelParams {
    backdrop: [f32; 4],
    value_type_step: [f32; 4],
    fit: [f32; 4],
    value_conversion_flags: u32,
    _padding: [u32; 3],
}

/// Where texels encoded as `from`, to be encoded as `to`, are filtered,
/// which follows their type: a colour in linear premultiplied light,
/// averaging what its pixels emit without the colour of transparent ones
/// bleeding in - one without alpha, or whose alpha is dropped, plainly, its
/// alpha never hiding its colour; a direction unmapped, to be renormalised
/// once averaged (`TexelSteps::between`); plain numbers as they are. A
/// colour composited over its backdrop is too, its
/// alpha set to 1 once there. `Radiance` is filtered as `Radiance`, relative
/// to the reference white, with all it holds, and shown as a `Color` once
/// filtered. A `Color`'s range is `from`'s: filtering colours in [0, 1]
/// keeps them there; an overshoot is clamped afterwards if `to` is in range.
fn filtered_in(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> Encoding {
    let keeps_alpha = to.has_alpha() || is_composited_into(from, to, alpha_removal);
    let alpha = if keeps_alpha {
        AlphaEncoding::Premultiplied
    } else {
        AlphaEncoding::Opaque
    };
    match to {
        Encoding::Color { .. } | Encoding::Radiance { .. }
            if from.value_type() == ValueType::Radiance =>
        {
            Encoding::relative_radiance(alpha)
        }
        Encoding::Color { .. } | Encoding::Radiance { .. } => {
            let linear = Encoding::linear_color(alpha);
            if from.is_in_range() {
                linear.narrowed_into_range()
            } else {
                linear
            }
        }
        Encoding::Direction3D { frame, .. } => Encoding::Direction3D {
            frame: *frame,
            remap: DirectionRemap::None,
        },
        other => *other,
    }
}

/// Whether a colour encoded as `from` loses its alpha into `to` as it shows
/// over its backdrop: its light times its alpha, plus the backdrop's.
fn is_composited_into(from: &Encoding, to: &Encoding, alpha_removal: AlphaRemoval) -> bool {
    from.has_alpha() && to.alpha() == Some(AlphaEncoding::Opaque) && alpha_removal.is_composite()
}

/// What is done to a texel, in this order ([`TexelStep::IN_ORDER`]): OkLCh to Oklab,
/// unpremultiply, composite over its backdrop, set its alpha to 1, decode sRGB to linear, Oklab to
/// linear sRGB, raise its alpha into range, unmap a direction out of [0, 1], normalise it, take
/// `Radiance` out of nits, tonemap it, read it (after filtering), put it in nits, clamp a colour
/// into [0, 1], linear sRGB to Oklab, encode linear to sRGB, map a direction into [0, 1],
/// premultiply, Oklab to OkLCh.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TexelSteps {
    /// A colour in OkLCh into Oklab.
    pub from_oklch: bool,
    pub unpremultiply: Option<Unpremultiply>,
    /// Out of a colour in linear premultiplied light, compositing it over
    /// `TexelConversion::backdrop` before its alpha is set to 1: adding
    /// the backdrop where its alpha leaves room.
    pub composite: bool,
    /// Into a colour with alpha from one without (`AlphaEncoding::Opaque`),
    /// whose alpha channel holds 1; out of one, its alpha dropped
    /// (`AlphaRemoval::Drop`), or composited once in linear premultiplied
    /// light (`composite`).
    pub make_opaque: bool,
    pub decode_srgb: bool,
    /// A colour in Oklab into linear sRGB.
    pub from_oklab: bool,
    /// Out of a premultiplied Lab colour, unpremultiplied plainly, into straight RGB alpha in
    /// [0, 1]: in linear straight light, its alpha raised to keep the light past 1, as one in
    /// linear premultiplied light is (`Unpremultiply::RaisingAlphaIntoRange`).
    pub raise_alpha_into_range: bool,
    pub unmap_direction: bool,
    pub normalize: bool,
    /// `Radiance` from nits to relative to the reference white
    /// (`REFERENCE_WHITE_IN_NITS`).
    pub from_nits: bool,
    /// `Radiance` shown as a `Color` through the tonemap, in linear straight
    /// light (`RadianceToColor::Tonemap`).
    pub tonemap: bool,
    /// `Radiance` from relative to the reference white to nits.
    pub to_nits: bool,
    /// A `Color`'s channels into [0, 1], in straight light: what
    /// the compiler narrows an overshoot into an encoding in range by.
    pub clamp_into_range: bool,
    /// A colour in linear sRGB into Oklab.
    pub to_oklab: bool,
    pub encode_srgb: bool,
    pub map_direction: bool,
    pub premultiply: bool,
    /// A colour in Oklab into OkLCh.
    pub to_oklch: bool,
}

/// How a premultiplied colour is unpremultiplied ([`TexelSteps::unpremultiply`]).
/// Premultiplied, it may hold light beyond its alpha (`rgb > a`: a glow,
/// additive sprites overlapping), which straight alpha holds only with its
/// alpha raised: just enough to keep that light, so that it shows the same
/// over black, rather than clipped or dimmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unpremultiply {
    /// Its light divided by its alpha: for a colour premultiplied again
    /// afterwards by the same alpha, or whose alpha is dropped.
    Plainly,
    /// Into straight alpha whose channels hold [0, 1]: its alpha raised up
    /// to its brightest channel.
    RaisingAlphaIntoRange,
    /// Into straight alpha whose channels pass 1: its alpha raised only
    /// where it is so close to 0 that a channel would pass
    /// [`MAX_UNBOUNDED_STRAIGHT_CHANNEL`] - light at alpha 0 among them.
    RaisingAlphaNearZero,
}

/// The largest channel unpremultiplying writes into straight alpha without
/// bound ([`Unpremultiply::RaisingAlphaNearZero`]): `f16`'s largest finite
/// value, which every float width holds.
const MAX_UNBOUNDED_STRAIGHT_CHANNEL: f32 = 65504.;

impl TexelSteps {
    /// From a texel encoded as `from` to one encoded as `to`, their formats
    /// aside: a colour's space and alpha, a direction's
    /// mapping - renormalised on the way, since a quantised or an averaged
    /// one is no longer of unit length. A colour losing its alpha loses it as
    /// `alpha_removal` says. Errs between two ValueTypes, and where another part
    /// differs (a direction's frame), and where a colour composited over its
    /// backdrop is not in linear premultiplied light already
    /// (`TexelConversion::between` goes through it). `Radiance` into a
    /// `Color` is shown as `losses` says: tonemapped, or clamped.
    pub fn between(from: &Encoding, to: &Encoding, losses: ColorLosses) -> Result<Self> {
        match (from, to) {
            (
                Encoding::Color { .. } | Encoding::Radiance { .. },
                Encoding::Color { .. } | Encoding::Radiance { .. },
            ) => Self::between_colors(from, to, losses),
            (
                Encoding::Direction3D {
                    frame: from_frame,
                    remap: from_remap,
                },
                Encoding::Direction3D {
                    frame: to_frame,
                    remap: to_remap,
                },
            ) => {
                if from_frame != to_frame {
                    return Err(unsupported_error!(
                        "converting directions from the {from_frame:?} frame to the {to_frame:?} frame"
                    ));
                }
                let is_mapped = |remap: &DirectionRemap| *remap == DirectionRemap::HalfOffset;
                Ok(Self {
                    unmap_direction: is_mapped(from_remap),
                    normalize: true,
                    map_direction: is_mapped(to_remap),
                    ..Self::default()
                })
            }
            _ if from == to => Ok(Self::default()),
            _ if from.value_type() == to.value_type() => Err(unsupported_error!(
                "converting an image from {from:?} to {to:?}"
            )),
            _ => Err(internal_error!(
                "an image of {:?} read as {:?}: no conversion turns one ValueType into another",
                from.value_type(),
                to.value_type()
            )),
        }
    }

    fn between_colors(from: &Encoding, to: &Encoding, losses: ColorLosses) -> Result<Self> {
        let parts = |encoding: &Encoding| match (encoding.color_space(), encoding.alpha()) {
            (Some(space), Some(alpha)) => Ok((space.id(), alpha)),
            _ => Err(internal_error!("{encoding:?} is not a colour to convert")),
        };
        let ((from_space, from_alpha), (to_space, to_alpha)) = (parts(from)?, parts(to)?);
        let premultiplied = |alpha| alpha == AlphaEncoding::Premultiplied;
        let space_changes = from_space != to_space;
        let alpha_changes = from_alpha != to_alpha;
        let is_lab = |space| matches!(space, ColorSpaceId::Oklab | ColorSpaceId::OkLCh);
        // A colour in linear premultiplied light is its light times its
        // alpha: compositing it adds the backdrop where alpha leaves room,
        // and sets its alpha to 1.
        let composites = is_composited_into(from, to, losses.alpha);
        let is_linear_premultiplied =
            (from_space, from_alpha) == (ColorSpaceId::LinearSrgb, AlphaEncoding::Premultiplied);
        if composites && !is_linear_premultiplied {
            return Err(internal_error!(
                "{from:?} composited over its backdrop into {to:?} without going through linear premultiplied light"
            ));
        }
        // An overshoot read where only [0, 1] is: clamped, in straight light.
        let clamps = from.is_clamped_into(to);
        // The compiler shows `Radiance` as a `Color` where an image is
        // declared `Radiance`, which it holds.
        if losses.radiance.is_some() && from.value_type() != ValueType::Radiance {
            return Err(internal_error!(
                "an image declared `Radiance`, to show as a `Color`, holds {from:?}"
            ));
        }
        let tonemaps = losses.radiance == Some(RadianceToColor::Tonemap)
            && to.value_type() == ValueType::Color;
        let is_nits = |encoding: &Encoding| encoding.radiance_unit() == Some(RadianceUnit::Nits);
        // Premultiplied colours are multiplied in their own space: one
        // changing space, clamped or tonemapped, is unpremultiplied first,
        // and premultiplied after. Dropping an alpha keeps the straight
        // colour. A scale is the same premultiplied or not.
        let changes_straight = alpha_changes || space_changes || clamps || tonemaps;
        // Into straight alpha, light beyond the alpha is kept by raising it:
        // into [0, 1] up to the brightest channel, unless a tonemap is what
        // brings the light there. Raised by RGB channels only: a Lab colour's
        // axes are no light.
        // A Lab colour is unpremultiplied plainly, then raised into range once in linear light.
        let raises_into_range =
            to_alpha == AlphaEncoding::Straight && to.is_in_range() && !tonemaps;
        let unpremultiply = match to_alpha {
            _ if is_lab(from_space) => Unpremultiply::Plainly,
            AlphaEncoding::Straight if raises_into_range => Unpremultiply::RaisingAlphaIntoRange,
            AlphaEncoding::Straight => Unpremultiply::RaisingAlphaNearZero,
            AlphaEncoding::Premultiplied | AlphaEncoding::Opaque => Unpremultiply::Plainly,
        };
        let unpremultiplies = premultiplied(from_alpha) && changes_straight && !composites;
        Ok(Self {
            from_oklch: space_changes && from_space == ColorSpaceId::OkLCh,
            unpremultiply: unpremultiplies.then_some(unpremultiply),
            raise_alpha_into_range: unpremultiplies
                && raises_into_range
                && is_lab(from_space)
                && !is_lab(to_space),
            make_opaque: alpha_changes && !(from_alpha.has_alpha() && to_alpha.has_alpha()),
            composite: composites,
            decode_srgb: space_changes && from_space == ColorSpaceId::Srgb,
            from_oklab: space_changes && is_lab(from_space),
            from_nits: is_nits(from) && !is_nits(to),
            tonemap: tonemaps,
            to_nits: is_nits(to) && !is_nits(from),
            clamp_into_range: clamps,
            to_oklab: space_changes && is_lab(to_space),
            encode_srgb: space_changes && to_space == ColorSpaceId::Srgb,
            premultiply: premultiplied(to_alpha) && changes_straight,
            to_oklch: space_changes && to_space == ColorSpaceId::OkLCh,
            ..Self::default()
        })
    }

    /// The steps it takes, in the order a texel goes through them.
    fn in_order(self) -> impl Iterator<Item = TexelStep> {
        TexelStep::IN_ORDER
            .into_iter()
            .filter(move |step| step.is_in(&self))
    }

    /// Each step's flag, the bit at its index in [`TexelStep::IN_ORDER`].
    fn flags(self) -> u32 {
        TexelStep::IN_ORDER
            .iter()
            .enumerate()
            .fold(0, |flags, (bit, step)| {
                flags | u32::from(step.is_in(&self)) << bit
            })
    }

    /// `texel` taken through its steps on the CPU, as the shaders do,
    /// composited over `backdrop` in linear light.
    fn applied_to(self, texel: [f32; 4], backdrop: [f32; 3]) -> [f32; 4] {
        self.in_order()
            .fold(texel, |texel, step| step.applied_to(texel, backdrop))
    }

    /// The WGSL taking the `vec4<f32>` `texel` through its steps, composited
    /// over the `vec3<f32>` `backdrop`.
    fn wgsl_applied_to(self, texel: &str, backdrop: &str) -> String {
        self.in_order().fold(texel.to_owned(), |texel, step| {
            step.wgsl_applied_to(&texel, backdrop)
        })
    }
}

/// One of [`TexelSteps`]' steps, each applied by its function of
/// `encoding_conversion.wgsl` - which `texel_conversion.wgsl` calls by its
/// flag - and on the CPU by [`TexelStep::applied_to`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TexelStep {
    FromOklch,
    Unpremultiply(Unpremultiply),
    Composite,
    MakeOpaque,
    DecodeSrgb,
    FromOklab,
    RaiseAlphaIntoRange,
    UnmapDirection,
    Normalize,
    FromNits,
    Tonemap,
    ToNits,
    ClampIntoRange,
    ToOklab,
    EncodeSrgb,
    MapDirection,
    Premultiply,
    ToOklch,
}

impl TexelStep {
    /// In the order a texel goes through them, a filtered texel's value
    /// conversion (`TexelValueConversion`) between `Tonemap` and `ToNits`.
    // Premultiplying scales a space's non-periodic axes alone (`slots::Axis`): OkLCh's lightness
    // and chroma, which its polar steps carry over unchanged, so they sit outside
    // (un)premultiplying, where a colour is Cartesian.
    const IN_ORDER: [TexelStep; 20] = [
        TexelStep::FromOklch,
        TexelStep::Unpremultiply(Unpremultiply::Plainly),
        TexelStep::Unpremultiply(Unpremultiply::RaisingAlphaIntoRange),
        TexelStep::Unpremultiply(Unpremultiply::RaisingAlphaNearZero),
        TexelStep::Composite,
        TexelStep::MakeOpaque,
        TexelStep::DecodeSrgb,
        TexelStep::FromOklab,
        TexelStep::RaiseAlphaIntoRange,
        TexelStep::UnmapDirection,
        TexelStep::Normalize,
        TexelStep::FromNits,
        TexelStep::Tonemap,
        TexelStep::ToNits,
        TexelStep::ClampIntoRange,
        TexelStep::ToOklab,
        TexelStep::EncodeSrgb,
        TexelStep::MapDirection,
        TexelStep::Premultiply,
        TexelStep::ToOklch,
    ];

    /// The name the shaders know its flag by.
    fn flag_name(self) -> &'static str {
        match self {
            TexelStep::FromOklch => "FROM_OKLCH",
            TexelStep::Unpremultiply(Unpremultiply::Plainly) => "UNPREMULTIPLY",
            TexelStep::Unpremultiply(Unpremultiply::RaisingAlphaIntoRange) => {
                "UNPREMULTIPLY_RAISING_ALPHA_INTO_RANGE"
            }
            TexelStep::Unpremultiply(Unpremultiply::RaisingAlphaNearZero) => {
                "UNPREMULTIPLY_RAISING_ALPHA_NEAR_ZERO"
            }
            TexelStep::Composite => "COMPOSITE",
            TexelStep::MakeOpaque => "MAKE_OPAQUE",
            TexelStep::DecodeSrgb => "DECODE_SRGB",
            TexelStep::FromOklab => "FROM_OKLAB",
            TexelStep::RaiseAlphaIntoRange => "RAISE_ALPHA_INTO_RANGE",
            TexelStep::UnmapDirection => "UNMAP_DIRECTION",
            TexelStep::Normalize => "NORMALIZE",
            TexelStep::FromNits => "FROM_NITS",
            TexelStep::Tonemap => "TONEMAP",
            TexelStep::ToNits => "TO_NITS",
            TexelStep::ClampIntoRange => "CLAMP_INTO_RANGE",
            TexelStep::ToOklab => "TO_OKLAB",
            TexelStep::EncodeSrgb => "ENCODE_SRGB",
            TexelStep::MapDirection => "MAP_DIRECTION",
            TexelStep::Premultiply => "PREMULTIPLY",
            TexelStep::ToOklch => "TO_OKLCH",
        }
    }

    fn is_in(self, steps: &TexelSteps) -> bool {
        match self {
            TexelStep::FromOklch => steps.from_oklch,
            TexelStep::Unpremultiply(how) => steps.unpremultiply == Some(how),
            TexelStep::Composite => steps.composite,
            TexelStep::MakeOpaque => steps.make_opaque,
            TexelStep::DecodeSrgb => steps.decode_srgb,
            TexelStep::FromOklab => steps.from_oklab,
            TexelStep::RaiseAlphaIntoRange => steps.raise_alpha_into_range,
            TexelStep::UnmapDirection => steps.unmap_direction,
            TexelStep::Normalize => steps.normalize,
            TexelStep::FromNits => steps.from_nits,
            TexelStep::Tonemap => steps.tonemap,
            TexelStep::ToNits => steps.to_nits,
            TexelStep::ClampIntoRange => steps.clamp_into_range,
            TexelStep::ToOklab => steps.to_oklab,
            TexelStep::EncodeSrgb => steps.encode_srgb,
            TexelStep::MapDirection => steps.map_direction,
            TexelStep::Premultiply => steps.premultiply,
            TexelStep::ToOklch => steps.to_oklch,
        }
    }

    /// The call of its function of `encoding_conversion.wgsl` on the
    /// `vec4<f32>` `texel`, composited over the `vec3<f32>` `backdrop`.
    fn wgsl_applied_to(self, texel: &str, backdrop: &str) -> String {
        match self {
            TexelStep::FromOklch => format!("texel_from_oklch({texel})"),
            TexelStep::Unpremultiply(Unpremultiply::Plainly) => {
                format!("texel_unpremultiplied({texel})")
            }
            TexelStep::Unpremultiply(Unpremultiply::RaisingAlphaIntoRange) => {
                format!("texel_unpremultiplied_raising_alpha({texel}, 1.0)")
            }
            TexelStep::Unpremultiply(Unpremultiply::RaisingAlphaNearZero) => format!(
                "texel_unpremultiplied_raising_alpha({texel}, MAX_UNBOUNDED_STRAIGHT_CHANNEL)"
            ),
            TexelStep::Composite => format!("texel_composited({texel}, {backdrop})"),
            TexelStep::MakeOpaque => format!("texel_made_opaque({texel})"),
            TexelStep::DecodeSrgb => format!("texel_decoded_from_srgb({texel})"),
            TexelStep::FromOklab => format!("texel_from_oklab({texel})"),
            TexelStep::RaiseAlphaIntoRange => {
                format!("texel_unpremultiplied_raising_alpha(texel_premultiplied({texel}), 1.0)")
            }
            TexelStep::UnmapDirection => format!("texel_direction_unmapped({texel})"),
            TexelStep::Normalize => format!("texel_direction_normalized({texel})"),
            TexelStep::FromNits => format!("texel_from_nits({texel})"),
            TexelStep::Tonemap => format!("texel_tonemapped({texel})"),
            TexelStep::ToNits => format!("texel_to_nits({texel})"),
            TexelStep::ClampIntoRange => format!("texel_clamped_into_range({texel})"),
            TexelStep::ToOklab => format!("texel_to_oklab({texel})"),
            TexelStep::EncodeSrgb => format!("texel_encoded_to_srgb({texel})"),
            TexelStep::MapDirection => format!("texel_direction_mapped({texel})"),
            TexelStep::Premultiply => format!("texel_premultiplied({texel})"),
            TexelStep::ToOklch => format!("texel_to_oklch({texel})"),
        }
    }

    /// What its function of `encoding_conversion.wgsl` does, on the CPU.
    fn applied_to(self, texel: [f32; 4], backdrop: [f32; 3]) -> [f32; 4] {
        let [red, green, blue, alpha] = texel;
        let with_rgb = |[red, green, blue]: [f32; 3]| [red, green, blue, alpha];
        let rgb = [red, green, blue];
        match self {
            TexelStep::FromOklch => with_rgb(oklab_from_oklch(rgb)),
            TexelStep::Unpremultiply(Unpremultiply::Plainly) => {
                with_rgb(rgb.map(|channel| channel / alpha.max(1e-6)))
            }
            TexelStep::Unpremultiply(Unpremultiply::RaisingAlphaIntoRange) => {
                unpremultiplied_raising_alpha(texel, 1.)
            }
            TexelStep::Unpremultiply(Unpremultiply::RaisingAlphaNearZero) => {
                unpremultiplied_raising_alpha(texel, MAX_UNBOUNDED_STRAIGHT_CHANNEL)
            }
            TexelStep::Composite => {
                let [behind_red, behind_green, behind_blue] = backdrop;
                let over = |channel: f32, behind: f32| channel + behind * (1. - alpha);
                [
                    over(red, behind_red),
                    over(green, behind_green),
                    over(blue, behind_blue),
                    alpha,
                ]
            }
            TexelStep::MakeOpaque => [red, green, blue, 1.],
            TexelStep::DecodeSrgb => with_rgb(rgb.map(srgb_channel_to_linear)),
            TexelStep::FromOklab => with_rgb(linear_srgb_from_oklab(rgb)),
            TexelStep::RaiseAlphaIntoRange => {
                let premultiplied = TexelStep::Premultiply.applied_to(texel, backdrop);
                unpremultiplied_raising_alpha(premultiplied, 1.)
            }
            TexelStep::UnmapDirection => with_rgb(rgb.map(|component| component * 2. - 1.)),
            TexelStep::Normalize => {
                let length = rgb
                    .iter()
                    .map(|component| component * component)
                    .sum::<f32>();
                // A zero vector stays zero, as in the shader.
                let length = length.sqrt().max(1e-20);
                with_rgb(rgb.map(|component| component / length))
            }
            TexelStep::FromNits => with_rgb(rgb.map(|channel| channel / REFERENCE_WHITE_IN_NITS)),
            TexelStep::Tonemap => with_rgb(aces_fitted(rgb)),
            TexelStep::ToNits => with_rgb(rgb.map(|channel| channel * REFERENCE_WHITE_IN_NITS)),
            TexelStep::ClampIntoRange => with_rgb(rgb.map(|channel| channel.clamped(0., 1.))),
            TexelStep::ToOklab => with_rgb(oklab_from_linear_srgb(rgb)),
            TexelStep::EncodeSrgb => with_rgb(rgb.map(srgb_channel_from_linear)),
            TexelStep::MapDirection => with_rgb(rgb.map(|component| component * 0.5 + 0.5)),
            TexelStep::Premultiply => with_rgb(rgb.map(|channel| channel * alpha)),
            TexelStep::ToOklch => with_rgb(oklch_from_oklab(rgb)),
        }
    }
}

/// `encoding_conversion.wgsl`'s `texel_unpremultiplied_raising_alpha`.
fn unpremultiplied_raising_alpha(texel: [f32; 4], max_channel: f32) -> [f32; 4] {
    let [red, green, blue, alpha] = texel;
    let brightest = red.max(green).max(blue);
    let alpha = alpha.max(brightest / max_channel).min(1.);
    if alpha <= 0. {
        return [0.; 4];
    }
    [red / alpha, green / alpha, blue / alpha, alpha]
}

/// A shader module of `source`, `texel_conversion.wgsl` appended.
pub(crate) fn texel_conversion_shader(
    device: &wgpu::Device,
    label: &str,
    source: &str,
) -> Result<wgpu::ShaderModule> {
    create_shader_module(
        device,
        label,
        &(source.to_owned() + &texel_conversion_wgsl()),
    )
}

/// `texel_conversion.wgsl`, preceded by the constants naming each of `TexelSteps`' and
/// `TexelValueConversion`'s flags, which it reads - written once, by [`TexelSteps::flags`] and
/// `TexelValueConversion::flags` - and by the functions it calls, its `converted` among them,
/// written from [`TexelStep::IN_ORDER`].
fn texel_conversion_wgsl() -> String {
    let constants = |names: &mut dyn Iterator<Item = &str>| -> String {
        names
            .enumerate()
            .map(|(bit, name)| format!("const {name}: u32 = {}u;\n", 1u32 << bit))
            .collect()
    };
    constants(&mut TexelStep::IN_ORDER.iter().map(|step| step.flag_name()))
        + &constants(&mut ValueConversionFlag::iter().map(<&str>::from))
        + encoding_conversion_wgsl()
        + value_conversion_wgsl()
        + &converted_wgsl()
        + include_str!("texel_conversion.wgsl")
}

/// `fn converted(texel, steps, params, is_after_filtering) -> vec4<f32>`:
/// each step whose flag `steps` sets, in their order, each by the call
/// [`TexelStep::wgsl_applied_to`] writes, and the filtered texel's value
/// converted (`apply_value_conversion`) where [`TexelStep::IN_ORDER`] says.
fn converted_wgsl() -> String {
    let mut steps = String::new();
    for step in TexelStep::IN_ORDER {
        if step == TexelStep::ToNits {
            steps += r"
    if (is_after_filtering) {
        texel = vec4<f32>(apply_value_conversion(texel.rgb, params), texel.a);
    }";
        }
        steps += &format!(
            r"
    if ((steps & {}) != 0u) {{
        texel = {};
    }}",
            step.flag_name(),
            step.wgsl_applied_to("texel", "params.backdrop.rgb")
        );
    }
    format!(
        r"
fn converted(texel_in: vec4<f32>, steps: u32, params: TexelParams, is_after_filtering: bool) -> vec4<f32> {{
    var texel = texel_in;{steps}
    return texel;
}}
"
    )
}

/// `fn converted_by_flags(texel: vec4<f32>, flags: vec2<u32>) -> vec4<f32>`: `texel` through
/// each step the flags of [`TexelConversion::flags_for_a_value`] set, in their order, composited
/// over black, by the functions of [`encoding_conversion_wgsl`]: a value whose conversion is known
/// only at runtime, as a reader of a colour in a space an input names converts it.
// TODO(Color) each reader of a value whose space is known only at runtime carries every space's
// conversions, so a shader's size and compile time grow with the number of spaces (4 now; step 8's
// files may make it 20). If it bites, convert once where the value is produced into a known
// encoding - never a third kind of encoding knowledge.
pub fn converted_by_flags_wgsl() -> &'static str {
    static WGSL: LazyLock<String> = LazyLock::new(|| {
        let mut sets = String::new();
        for component in ["x", "y"] {
            for (bit, step) in TexelStep::IN_ORDER.into_iter().enumerate() {
                let mask = 1u32 << bit;
                let applied = step.wgsl_applied_to("converted", "vec3<f32>(0.0)");
                sets += &format!(
                    r"    if ((flags.{component} & {mask}u) != 0u) {{
        converted = {applied};
    }}
"
                );
            }
        }
        format!(
            r"fn converted_by_flags(texel: vec4<f32>, flags: vec2<u32>) -> vec4<f32> {{
    var converted = texel;
{sets}    return converted;
}}
"
        )
    });
    &WGSL
}

/// The WGSL functions converting a texel between two encodings of its ValueType,
/// one per step: `encoding_conversion.wgsl`'s, which an image's conversion
/// and [`TexelConversion::wgsl_applied_to`] call.
pub fn encoding_conversion_wgsl() -> &'static str {
    static WGSL: LazyLock<String> = LazyLock::new(|| {
        format!("const REFERENCE_WHITE_IN_NITS: f32 = {REFERENCE_WHITE_IN_NITS:?};\n")
            + &format!(
                "const MAX_UNBOUNDED_STRAIGHT_CHANNEL: f32 = {MAX_UNBOUNDED_STRAIGHT_CHANNEL:?};\n"
            )
            + include_str!("encoding_conversion.wgsl")
    });
    &WGSL
}

/// The WGSL functions converting one number as a wire's value conversion says
/// (`value_conversion.wgsl`, with [`luminance_wgsl`]'s), which an image's conversion applies to
/// each channel and a ValueFunction's conversion to what it computes: [`fit_wgsl`] and
/// [`affine_wgsl`] write calls of them. Written once: every ValueFunction's shader declares them.
pub fn value_conversion_wgsl() -> &'static str {
    static WGSL: LazyLock<String> =
        LazyLock::new(|| include_str!("value_conversion.wgsl").to_owned() + &luminance_wgsl());
    &WGSL
}

/// The `f32` WGSL expression `value`, an `f32` expression, fitted as `fit` says, by the function
/// of [`value_conversion_wgsl`] an image's conversion calls. An infinite bound of a clamp is
/// written as the largest `f32`, which no WGSL literal goes beyond. A user error on a bound
/// beyond an `f32`'s range.
pub fn fit_wgsl(fit: ResolvedFit, value: &str) -> Result<String> {
    Ok(match fit {
        ResolvedFit::Clamp { min, max } => {
            let bound =
                |bound: f64| wgsl_float_literal(bound.clamped(f32::MIN.into(), f32::MAX.into()));
            format!("clamp({value}, {}, {})", bound(min.0)?, bound(max.0)?)
        }
        ResolvedFit::Wrap { start, period } => format!(
            "wrapped_into({value}, {}, {})",
            wgsl_float_literal(start.0)?,
            wgsl_float_literal(period.0)?
        ),
        ResolvedFit::Remap(affine) => affine_wgsl(affine, value)?,
    })
}

/// The `f32` WGSL expression `value`, an `f32` expression, mapped by `affine`, by the function of
/// [`value_conversion_wgsl`] an image's conversion calls. A user error as [`fit_wgsl`].
pub fn affine_wgsl(affine: Affine, value: &str) -> Result<String> {
    Ok(format!(
        "affine_mapped({value}, {}, {})",
        wgsl_float_literal(affine.scale.0)?,
        wgsl_float_literal(affine.offset.0)?
    ))
}

/// `value` as a WGSL `f32` literal, parenthesized when negative. A user error beyond an `f32`'s
/// range.
pub fn wgsl_float_literal(value: f64) -> Result<String> {
    let single = value as f32;
    if !single.is_finite() {
        return Err(
            user_error!("{value} is beyond what a shader's 32-bit numbers hold")
                .fix("choose a number between -3.4e38 and 3.4e38"),
        );
    }
    Ok(if single < 0. {
        format!("({single:?})")
    } else {
        format!("{single:?}")
    })
}

/// The WGSL function `luminance(rgb: vec3<f32>) -> f32`, the luminance of a linear colour
/// ([`REC_709_LUMINANCE_WEIGHTS`]).
pub fn luminance_wgsl() -> String {
    let [red, green, blue] = REC_709_LUMINANCE_WEIGHTS;
    format!(
        "fn luminance(rgb: vec3<f32>) -> f32 {{ return dot(rgb, vec3<f32>({red:?}, {green:?}, {blue:?})); }}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::buffer_data::mapped_on_gpu;
    use slots::prelude::ColorValue;
    use slots::{ColorRange, ColorSpace, CoordinateFrame};
    use utils::FloatBits;

    /// Each fit a ValueFunction's conversion writes fits a number on the GPU as
    /// `ResolvedFit::fitted` does on the CPU: below, inside and past the domain, a
    /// negative one wrapped included.
    #[test]
    fn every_fit_is_applied_on_the_gpu_as_on_the_cpu() {
        let samples = [-2.75, -0.5, 0.0, 0.25, 1.0, 3.5];
        let fits = [
            ResolvedFit::Clamp {
                min: FloatBits(0.),
                max: FloatBits(1.),
            },
            ResolvedFit::Clamp {
                min: FloatBits(0.),
                max: FloatBits(f64::INFINITY),
            },
            ResolvedFit::Wrap {
                start: FloatBits(-1.),
                period: FloatBits(2.),
            },
            ResolvedFit::Remap(Affine::new(-0.5, 1.)),
        ];
        let elements: Vec<[f32; 4]> = samples.iter().map(|&value| [value; 4]).collect();
        let runtime = Runtime::new_headless().unwrap();
        for fit in fits {
            let fitted = fit_wgsl(fit, "source[index].x").unwrap();
            let on_the_gpu = mapped_on_gpu(
                &runtime,
                value_conversion_wgsl(),
                &format!("vec4<f32>({fitted})"),
                &elements,
            );
            for (gpu, sample) in on_the_gpu.iter().zip(samples) {
                let cpu = fit.fitted(sample.into()) as f32;
                assert!(
                    (gpu[0] - cpu).abs() <= 1e-5,
                    "{fit:?} of {sample}: {} on the GPU, {cpu} on the CPU",
                    gpu[0]
                );
            }
        }
    }

    /// Every step converts a texel on the GPU as on the CPU, by the
    /// function a value's conversion calls and through the flag an image's
    /// conversion sets: over light at alpha 0, an overshoot, a direction.
    #[test]
    fn every_step_is_applied_on_the_gpu_as_on_the_cpu() {
        assert!(
            TexelStep::IN_ORDER.len() <= 32,
            "a step's flag is one bit of a u32"
        );
        let texels = vec![
            [0.5, 0.25, 1.0, 1.0],
            [0.3, 0.6, 0.9, 0.0],
            [2.5, 0.4, 0.1, 0.5],
            [0.0, 0.0, 0.0, 0.0],
            [-0.5, 0.2, 0.8, 0.7],
        ];
        let backdrop = [0.25, 0.5, 0.75];
        let [red, green, blue] = backdrop;
        let backdrop_wgsl = format!("vec3<f32>({red:?}, {green:?}, {blue:?})");
        let params = format!(
            "TexelParams(vec4<f32>({backdrop_wgsl}, 1.0), vec4<f32>(0.0), vec4<f32>(0.0), 0u)"
        );
        let runtime = Runtime::new_headless().unwrap();
        for (bit, step) in TexelStep::IN_ORDER.into_iter().enumerate() {
            let on_the_cpu: Vec<[f32; 4]> = texels
                .iter()
                .map(|texel| step.applied_to(*texel, backdrop))
                .collect();
            let by_its_function = mapped_on_gpu(
                &runtime,
                &texel_conversion_wgsl(),
                &step.wgsl_applied_to("source[index]", &backdrop_wgsl),
                &texels,
            );
            let by_its_flag = mapped_on_gpu(
                &runtime,
                &texel_conversion_wgsl(),
                &format!("per_texel(source[index], {}u, {params})", 1u32 << bit),
                &texels,
            );
            for on_the_gpu in [by_its_function, by_its_flag] {
                for (gpu, cpu) in on_the_gpu.iter().zip(&on_the_cpu) {
                    for (gpu, cpu) in gpu.iter().zip(cpu) {
                        assert!(
                            (gpu - cpu).abs() <= 1e-3 * cpu.abs().max(1.),
                            "{step:?}: {gpu:?} on the GPU, {cpu:?} on the CPU"
                        );
                    }
                }
            }
        }
    }

    fn directions(remap: DirectionRemap, frame: CoordinateFrame) -> Encoding {
        Encoding::Direction3D { frame, remap }
    }

    /// A direction is unmapped out of [0, 1] before it is filtered, and
    /// renormalised then mapped back after.
    #[test]
    fn a_mapped_direction_is_filtered_unmapped() {
        let mapped = directions(DirectionRemap::HalfOffset, CoordinateFrame::Tangent);
        let conversion =
            TexelConversion::through_filtering(&mapped, &mapped, ColorLosses::default()).unwrap();
        assert!(conversion.per_texel.unmap_direction);
        assert!(conversion.after_filtering.normalize);
        assert!(conversion.after_filtering.map_direction);
    }

    fn srgb_in_range(alpha: AlphaEncoding) -> Encoding {
        Encoding::color(
            ColorSpace::Srgb {
                range: ColorRange::InRange,
            },
            alpha,
        )
    }

    fn linear_in_range(alpha: AlphaEncoding) -> Encoding {
        Encoding::color(
            ColorSpace::LinearSrgb {
                range: ColorRange::InRange,
            },
            alpha,
        )
    }

    fn light(unit: RadianceUnit, alpha: AlphaEncoding) -> Encoding {
        Encoding::Radiance { unit, alpha }
    }

    /// An overshoot read where only [0, 1] is is clamped, in straight light:
    /// a premultiplied one unpremultiplied around it. Nothing clamps what is
    /// in range already.
    #[test]
    fn an_overshoot_into_an_encoding_in_range_gets_a_clamp_step() {
        let premultiplied = AlphaEncoding::Premultiplied;
        let overshoot = Encoding::linear_color(premultiplied);
        let steps =
            TexelSteps::between(&overshoot, &linear_in_range(premultiplied), OVER_BLACK).unwrap();
        assert_eq!(steps.unpremultiply, Some(Unpremultiply::Plainly));
        assert!(steps.clamp_into_range && steps.premultiply);
        let in_range =
            TexelSteps::between(&linear_in_range(premultiplied), &overshoot, OVER_BLACK).unwrap();
        assert_eq!(in_range, TexelSteps::default());
        let into_range = TexelSteps::between(
            &light(RadianceUnit::Relative, premultiplied),
            &srgb_in_range(premultiplied),
            OVER_BLACK,
        )
        .unwrap();
        assert!(into_range.clamp_into_range && into_range.encode_srgb);
    }

    /// `Radiance` changing unit is scaled by the reference white, either
    /// way, and filtered relative to it.
    #[test]
    fn radiance_is_scaled_between_units() {
        let straight = AlphaEncoding::Straight;
        let (relative, nits) = (
            light(RadianceUnit::Relative, straight),
            light(RadianceUnit::Nits, straight),
        );
        let to_nits = TexelSteps::between(&relative, &nits, OVER_BLACK).unwrap();
        assert!(to_nits.to_nits && !to_nits.from_nits && !to_nits.clamp_into_range);
        let from_nits = TexelSteps::between(&nits, &relative, OVER_BLACK).unwrap();
        assert!(from_nits.from_nits && !from_nits.to_nits);
        let resampled = TexelConversion::through_filtering(&nits, &nits, OVER_BLACK).unwrap();
        assert!(resampled.per_texel.from_nits && resampled.after_filtering.to_nits);
    }

    /// `Radiance` shown as a `Color` is tonemapped once filtered, a
    /// premultiplied one in straight light; `Radiance` kept as `Radiance` is
    /// not, nor one shown clamped. A `Color`, even overshooting, is never
    /// shown as `Radiance` is: the compiler would have declared it wrong.
    #[test]
    fn only_radiance_into_a_color_is_tonemapped() {
        let tonemapped = |radiance| ColorLosses {
            radiance: Some(radiance),
            ..OVER_BLACK
        };
        let tonemaps = |from: &Encoding, to: &Encoding, radiance| {
            let conversion =
                TexelConversion::through_filtering(from, to, tonemapped(radiance)).unwrap();
            assert!(!conversion.per_texel.tonemap, "filtered first");
            conversion.after_filtering.tonemap
        };
        let premultiplied = AlphaEncoding::Premultiplied;
        let radiance = light(RadianceUnit::Relative, premultiplied);
        let color = srgb_in_range(premultiplied);
        assert!(tonemaps(&radiance, &color, RadianceToColor::Tonemap));
        assert!(!tonemaps(&radiance, &color, RadianceToColor::Clamp));
        assert!(!tonemaps(&radiance, &radiance, RadianceToColor::Tonemap));
        let overshoot = Encoding::linear_color(premultiplied);
        assert!(
            TexelConversion::through_filtering(
                &overshoot,
                &color,
                tonemapped(RadianceToColor::Tonemap)
            )
            .is_err(),
            "a `Color` shown as `Radiance` is declared wrong"
        );
        let copy = TexelSteps::between(&radiance, &color, tonemapped(RadianceToColor::Tonemap));
        let copy = copy.unwrap();
        assert!(copy.tonemap && copy.unpremultiply.is_some() && copy.premultiply);
    }

    /// An image's value conversion never shows `Radiance` as a `Color`: a
    /// conversion's losses do.
    #[test]
    fn radiance_shown_as_a_color_is_no_value_conversion() {
        let value_conversion = ResolvedValueConversion {
            value_type_step: Some(ValueTypeStep::Reading(WireReading::RadianceToColor(
                RadianceToColor::Tonemap,
            ))),
            fit: None,
        };
        let radiance = light(RadianceUnit::Relative, AlphaEncoding::Straight);
        assert!(
            TexelValueConversion::new(&value_conversion, &radiance, &ColorValue::ENCODING).is_err()
        );
    }

    const OVER_BLACK: ColorLosses = ColorLosses {
        alpha: AlphaRemoval::CompositeOver(Backdrop::BLACK),
        radiance: None,
    };

    const DROPPING: ColorLosses = ColorLosses {
        alpha: AlphaRemoval::Drop,
        radiance: None,
    };

    /// Over black, a colour loses its alpha as it shows: its light times its
    /// alpha, decoded to linear light and premultiplied there, as filtering
    /// does, then its alpha set to 1 and encoded - even a premultiplied
    /// colour staying in sRGB, premultiplied in the wrong space.
    #[test]
    fn removing_alpha_composites_over_black() {
        let composited = |from: &Encoding, to: &Encoding| {
            TexelConversion::between(from, to, OVER_BLACK).unwrap()
        };
        let opaque = srgb_in_range(AlphaEncoding::Opaque);
        let from_straight = composited(&Encoding::SRGB_STRAIGHT_IN_RANGE, &opaque);
        assert_eq!(
            from_straight.per_texel,
            TexelSteps {
                decode_srgb: true,
                premultiply: true,
                ..TexelSteps::default()
            }
        );
        assert_eq!(
            from_straight.after_filtering,
            TexelSteps {
                make_opaque: true,
                composite: true,
                encode_srgb: true,
                ..TexelSteps::default()
            }
        );
        let from_premultiplied = composited(&srgb_in_range(AlphaEncoding::Premultiplied), &opaque);
        assert!(from_premultiplied.per_texel.unpremultiply.is_some());
        let per_texel = from_premultiplied.per_texel;
        assert!(per_texel.decode_srgb && per_texel.premultiply);
        let from_linear = composited(
            &linear_in_range(AlphaEncoding::Premultiplied),
            &linear_in_range(AlphaEncoding::Opaque),
        );
        assert_eq!(
            from_linear.after_filtering,
            TexelSteps {
                make_opaque: true,
                composite: true,
                ..TexelSteps::default()
            }
        );
    }

    /// One set of steps premultiplies after it encodes, so it can't
    /// composite in linear light what isn't there already.
    #[test]
    fn compositing_outside_linear_premultiplied_light_is_refused() {
        let opaque = srgb_in_range(AlphaEncoding::Opaque);
        let steps = TexelSteps::between(&Encoding::SRGB_STRAIGHT_IN_RANGE, &opaque, OVER_BLACK);
        assert!(steps.is_err());
    }

    /// Dropping a straight alpha keeps the colour as it is, even where alpha
    /// is 0; a premultiplied one is unpremultiplied first.
    #[test]
    fn dropping_alpha_keeps_the_straight_colour() {
        let dropped =
            |from: &Encoding, to: &Encoding| TexelSteps::between(from, to, DROPPING).unwrap();
        let opaque = srgb_in_range(AlphaEncoding::Opaque);
        assert_eq!(
            dropped(&Encoding::SRGB_STRAIGHT_IN_RANGE, &opaque),
            TexelSteps {
                make_opaque: true,
                ..TexelSteps::default()
            }
        );
        let from_premultiplied = dropped(&srgb_in_range(AlphaEncoding::Premultiplied), &opaque);
        assert_eq!(
            from_premultiplied.unpremultiply,
            Some(Unpremultiply::Plainly)
        );
        assert!(from_premultiplied.make_opaque);
        assert!(!from_premultiplied.decode_srgb && !from_premultiplied.premultiply);
    }

    /// A colour gaining an alpha holds 1 there, whatever its texture's alpha
    /// channel held.
    #[test]
    fn a_colour_without_alpha_gains_an_alpha_of_one() {
        let opaque = srgb_in_range(AlphaEncoding::Opaque);
        for losses in [OVER_BLACK, DROPPING] {
            let into_straight =
                TexelSteps::between(&opaque, &Encoding::SRGB_STRAIGHT_IN_RANGE, losses).unwrap();
            assert!(into_straight.make_opaque && !into_straight.premultiply);
        }
    }

    /// A colour without alpha is averaged as it is: premultiplying it by an
    /// alpha it does not have would blacken it.
    #[test]
    fn a_colour_without_alpha_is_filtered_unpremultiplied() {
        let opaque = srgb_in_range(AlphaEncoding::Opaque);
        let conversion = TexelConversion::through_filtering(&opaque, &opaque, OVER_BLACK).unwrap();
        assert!(!conversion.per_texel.premultiply);
        assert!(conversion.after_filtering.unpremultiply.is_none());
        assert!(conversion.per_texel.decode_srgb && conversion.after_filtering.encode_srgb);
    }

    /// A colour composited over black while resampled is filtered in linear
    /// premultiplied light and composited once filtered, as a copy of the
    /// same size composites it; one whose alpha is dropped is filtered
    /// without it.
    #[test]
    fn a_colour_losing_its_alpha_is_filtered_as_its_removal_wants() {
        let opaque = srgb_in_range(AlphaEncoding::Opaque);
        let composited = TexelConversion::through_filtering(
            &Encoding::SRGB_STRAIGHT_IN_RANGE,
            &opaque,
            OVER_BLACK,
        )
        .unwrap();
        assert!(composited.per_texel.premultiply);
        assert_eq!(
            composited,
            TexelConversion::between(&Encoding::SRGB_STRAIGHT_IN_RANGE, &opaque, OVER_BLACK)
                .unwrap()
        );
        let dropped = TexelConversion::through_filtering(
            &Encoding::SRGB_STRAIGHT_IN_RANGE,
            &opaque,
            DROPPING,
        )
        .unwrap();
        assert!(dropped.per_texel.make_opaque && !dropped.per_texel.premultiply);
    }

    /// No conversion turns a direction into a colour, nor one space into
    /// another: that takes more than the texel (a tangent frame).
    #[test]
    fn what_no_texel_step_can_do_is_refused() {
        let tangent = directions(DirectionRemap::None, CoordinateFrame::Tangent);
        let world = directions(DirectionRemap::None, CoordinateFrame::World);
        let between = |from: &Encoding, to: &Encoding| TexelSteps::between(from, to, OVER_BLACK);
        assert!(between(&tangent, &world).is_err());
        assert!(between(&tangent, &Encoding::SRGB_STRAIGHT_IN_RANGE).is_err());
    }

    fn in_space(space: ColorSpaceId, alpha: AlphaEncoding) -> Encoding {
        Encoding::color(space.overshooting(), alpha)
    }

    /// A colour converted from each space into each other and back is the colour it was, in
    /// straight and premultiplied alpha, and the GPU converts it as the CPU does.
    #[test]
    fn every_colour_space_round_trips_through_every_other() {
        let linear_texels = [
            [0.8, 0.3, 0.1, 1.0],
            [0.2, 0.5, 0.9, 0.5],
            [1.5, 0.7, 0.2, 0.25],
        ];
        let runtime = Runtime::new_headless().unwrap();
        for alpha in [AlphaEncoding::Straight, AlphaEncoding::Premultiplied] {
            let linear = in_space(ColorSpaceId::LinearSrgb, AlphaEncoding::Straight);
            for from in ColorSpaceId::iter() {
                let from = in_space(from, alpha);
                let texels = (linear_texels.iter())
                    .map(|texel| {
                        (TexelConversion::between(&linear, &from, OVER_BLACK).unwrap())
                            .applied_to(*texel)
                            .unwrap()
                    })
                    .collect::<Vec<_>>();
                for to in ColorSpaceId::iter() {
                    let to = in_space(to, alpha);
                    let there = TexelConversion::between(&from, &to, OVER_BLACK).unwrap();
                    let back = TexelConversion::between(&to, &from, OVER_BLACK).unwrap();
                    let on_the_cpu = (texels.iter())
                        .map(|texel| there.applied_to(*texel).unwrap())
                        .collect::<Vec<_>>();
                    let on_the_gpu = mapped_on_gpu(
                        &runtime,
                        &texel_conversion_wgsl(),
                        &there.wgsl_applied_to("source[index]").unwrap(),
                        &texels,
                    );
                    let close = |actual: &[f32; 4], expected: &[f32; 4]| {
                        (actual.iter().zip(expected)).all(|(actual, expected)| {
                            (actual - expected).abs() <= 1e-3 * expected.abs().max(1.)
                        })
                    };
                    for ((texel, cpu), gpu) in texels.iter().zip(&on_the_cpu).zip(&on_the_gpu) {
                        assert!(
                            close(gpu, cpu),
                            "{from:?} to {to:?}: {gpu:?} on the GPU, {cpu:?} on the CPU"
                        );
                        let round_trip = back.applied_to(*cpu).unwrap();
                        assert!(
                            close(&round_trip, texel),
                            "{from:?} to {to:?} and back: {round_trip:?}, not {texel:?}"
                        );
                    }
                }
            }
        }
    }

    /// A premultiplied Lab colour brighter than white, converted into straight sRGB in [0, 1],
    /// keeps its light by raising its alpha, as the same colour in linear premultiplied light
    /// does, on the CPU and the GPU alike.
    #[test]
    fn a_lab_colour_into_straight_range_raises_its_alpha_as_linear_light_does() {
        let linear = in_space(ColorSpaceId::LinearSrgb, AlphaEncoding::Premultiplied);
        let target = Encoding::SRGB_STRAIGHT_IN_RANGE;
        // Light 1.5 times white in red, at a quarter of coverage.
        let texel = [0.375, 0.175, 0.05, 0.25];
        let expected = (TexelConversion::between(&linear, &target, OVER_BLACK).unwrap())
            .applied_to(texel)
            .unwrap();
        assert!(expected[3] > 0.3, "{expected:?}: its alpha raised");
        let close = |actual: &[f32; 4]| {
            (actual.iter().zip(&expected))
                .all(|(actual, expected)| (actual - expected).abs() < 1e-3)
        };
        let runtime = Runtime::new_headless().unwrap();
        for space in [ColorSpaceId::Oklab, ColorSpaceId::OkLCh] {
            let lab = in_space(space, AlphaEncoding::Premultiplied);
            let in_lab = (TexelConversion::between(&linear, &lab, OVER_BLACK).unwrap())
                .applied_to(texel)
                .unwrap();
            let there = TexelConversion::between(&lab, &target, OVER_BLACK).unwrap();
            let on_the_cpu = there.applied_to(in_lab).unwrap();
            assert!(
                close(&on_the_cpu),
                "{space:?}: {on_the_cpu:?}, not {expected:?}"
            );
            let on_the_gpu = mapped_on_gpu(
                &runtime,
                &texel_conversion_wgsl(),
                &there.wgsl_applied_to("source[index]").unwrap(),
                &[in_lab],
            );
            assert!(
                close(&on_the_gpu[0]),
                "{space:?}: {:?} on the GPU",
                on_the_gpu[0]
            );
        }
    }

    /// A premultiplied OkLCh colour scales its lightness and chroma by its alpha, never its hue.
    #[test]
    fn a_premultiplied_oklch_colour_keeps_its_hue() {
        let linear = in_space(ColorSpaceId::LinearSrgb, AlphaEncoding::Straight);
        let into = |alpha| {
            let conversion = TexelConversion::between(
                &linear,
                &in_space(ColorSpaceId::OkLCh, alpha),
                OVER_BLACK,
            )
            .unwrap();
            conversion.applied_to([0.2, 0.5, 0.9, 0.5]).unwrap()
        };
        let [lightness, chroma, hue, _] = into(AlphaEncoding::Straight);
        let premultiplied = into(AlphaEncoding::Premultiplied);
        let expected = [lightness * 0.5, chroma * 0.5, hue, 0.5];
        for (actual, expected) in premultiplied.iter().zip(expected) {
            assert!(
                (actual - expected).abs() < 1e-4,
                "{premultiplied:?}, not {expected:?}"
            );
        }
    }
}
