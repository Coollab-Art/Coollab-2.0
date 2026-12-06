use super::Encoding;
use crate::RadianceToColor;
use serde::{Deserialize, Serialize};
use utils::{FloatBits, Result, user_error};

/// Which `Color`s an encoding holds. A unorm format holds [0, 1] only, so only an `InRange`
/// colour sits in one (`Encoding::admits`). See `271-Color and Radiance.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ColorRange {
    /// [0, 1] only, as its producer promises (a tonemapped render, a PNG): what a unorm format
    /// holds, and what a float one may too.
    InRange,
    /// Past 1 too (additive accumulation, a feedback buffer). Read where
    /// only [0, 1] is, it is clamped by the compiler.
    Overshoot,
}

/// What `Radiance` is measured in. See `271-Color and Radiance.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum RadianceUnit {
    /// 1 is the reference white: what renderers and EXR files produce, and a
    /// tonemap expects.
    Relative,
    /// Candela per square metre, absolute: an HDR display's signal, a
    /// physical camera's.
    Nits,
}

/// The luminance of the reference white, in nits (BT.2408): what converts
/// `Radiance` between `RadianceUnit`s.
pub const REFERENCE_WHITE_IN_NITS: f32 = 203.;

impl RadianceUnit {
    /// The reference white, in this unit.
    pub fn reference_white(self) -> f32 {
        match self {
            RadianceUnit::Relative => 1.,
            RadianceUnit::Nits => REFERENCE_WHITE_IN_NITS,
        }
    }
}

/// How a colour's channels relate to linear light, in Rec. 709 primaries: the one axis today's
/// colour encodings differ by (primaries and models join when a second value exists).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Transfer {
    /// sRGB's curve: what a picker shows and a PNG stores.
    Srgb,
    /// Linear light, where colours blend and add up.
    Linear,
}

impl Transfer {
    /// A channel of this transfer in linear light, as `encoding_conversion.wgsl`
    /// decodes it.
    pub fn channel_to_linear(self, channel: f32) -> f32 {
        match self {
            Transfer::Srgb if channel <= 0.04045 => channel / 12.92,
            Transfer::Srgb => ((channel + 0.055) / 1.055).powf(2.4),
            Transfer::Linear => channel,
        }
    }

    /// A channel in linear light encoded with this transfer, as
    /// `encoding_conversion.wgsl` encodes it.
    pub fn channel_from_linear(self, linear: f32) -> f32 {
        match self {
            Transfer::Srgb if linear <= 0.0031308 => linear * 12.92,
            Transfer::Srgb => 1.055 * linear.powf(1. / 2.4) - 0.055,
            Transfer::Linear => linear,
        }
    }
}

/// How a colour's alpha relates to its other channels: `Opaque` exactly for
/// a type without alpha (`Signature::verify`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum AlphaEncoding {
    /// The colour as it is, its alpha beside it: what a picker shows, and a
    /// PNG stores.
    Straight,
    /// The colour multiplied by its alpha: what blending and filtering read
    /// right. Loses the colour where alpha is 0.
    Premultiplied,
    /// No alpha: the colour of a type without one. Where its storage has an
    /// alpha channel (a texture's fourth), it holds 1.
    Opaque,
}

impl AlphaEncoding {
    /// Whether it stores an alpha, as a type with alpha needs.
    pub fn has_alpha(self) -> bool {
        match self {
            AlphaEncoding::Straight | AlphaEncoding::Premultiplied => true,
            AlphaEncoding::Opaque => false,
        }
    }
}

/// How a colour with alpha loses it, for a reader of colours without
/// (`AlphaEncoding::Opaque`), or on a wire into one (a `Conversion`'s alpha
/// step). Either way its alpha becomes 1.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, schemars::JsonSchema)]
pub enum AlphaRemoval {
    /// What it shows over an opaque backdrop: its light times its alpha,
    /// plus the backdrop's times the rest, mixed in linear light as a colour
    /// is filtered. Over black by default: transparent pixels turn black, as
    /// an opaque window shows them.
    CompositeOver(Backdrop),
    /// Its straight colour, as it is even where alpha is 0: for a reader that
    /// says its alpha means nothing (a glTF material in OPAQUE mode).
    Drop,
}

impl Default for AlphaRemoval {
    fn default() -> Self {
        AlphaRemoval::CompositeOver(Backdrop::BLACK)
    }
}

/// How a colour converted into an encoding that can't hold all of it loses
/// what doesn't fit, as its reader declares or a wire chose.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct ColorLosses {
    /// Its alpha, for an encoding without (`AlphaEncoding::Opaque`).
    pub alpha: AlphaRemoval,
    /// `Radiance` shown as a `Color`, where the compiler decided the image
    /// holds `Radiance` and its reader none. `None` elsewhere: `Radiance`
    /// converted into a `Color` all the same is clamped, as an overshoot
    /// is into [0, 1].
    pub radiance: Option<RadianceToColor>,
}

impl ColorLosses {
    /// Whether converting `from` into `to` clamps a colour past 1 into
    /// [0, 1]: `Radiance` shown as a `Color` is tonemapped instead.
    pub fn clamps_an_overshoot(&self, from: &Encoding, to: &Encoding) -> bool {
        self.radiance.is_none() && from.is_clamped_into(to)
    }
}

/// The opaque colour a colour is composited over, as a picker shows it: in
/// sRGB (`ColorValue::ENCODING`'s transfer). Compared and hashed by its bits,
/// as a `Domain`'s bounds are.
#[derive(
    Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
pub struct Backdrop {
    pub red: FloatBits<f32>,
    pub green: FloatBits<f32>,
    pub blue: FloatBits<f32>,
}

impl Backdrop {
    pub const BLACK: Backdrop = Backdrop::new([0., 0., 0.]);

    pub const fn new([red, green, blue]: [f32; 3]) -> Self {
        Self {
            red: FloatBits(red),
            green: FloatBits(green),
            blue: FloatBits(blue),
        }
    }

    pub fn in_linear_light(self) -> [f32; 3] {
        self.channels()
            .map(|channel| Transfer::Srgb.channel_to_linear(channel))
    }

    pub fn channels(self) -> [f32; 3] {
        [self.red.0, self.green.0, self.blue.0]
    }
}

impl AlphaRemoval {
    /// `color`, straight with `transfer`, without its alpha: its alpha is 1.
    pub fn removed_from(self, [red, green, blue, alpha]: [f32; 4], transfer: Transfer) -> [f32; 4] {
        match self {
            AlphaRemoval::CompositeOver(backdrop) => {
                let [behind_red, behind_green, behind_blue] = backdrop.in_linear_light();
                let composited = |channel, behind: f32| {
                    transfer.channel_from_linear(
                        transfer.channel_to_linear(channel) * alpha + behind * (1. - alpha),
                    )
                };
                [
                    composited(red, behind_red),
                    composited(green, behind_green),
                    composited(blue, behind_blue),
                    1.,
                ]
            }
            AlphaRemoval::Drop => [red, green, blue, 1.],
        }
    }

    pub fn is_composite(self) -> bool {
        match self {
            AlphaRemoval::CompositeOver(_) => true,
            AlphaRemoval::Drop => false,
        }
    }
}

/// The admission of a colour of `transfer` and `range` into `format` (`Encoding::admits`): a
/// float format holds any; a unorm one, packed or not, a colour in [0, 1] only, never a linear
/// one in 8 bits, which band its dark tones; the packed unsigned floats an overshoot too.
pub(super) fn color_admits(
    transfer: Transfer,
    range: ColorRange,
    format: &super::Format,
) -> Result<()> {
    use super::{Bits, Normalisation, Packing, Scalar};
    let is_unorm = match (format.scalar, format.normalised, format.packing) {
        (
            Scalar::Float,
            Normalisation::None,
            Packing::None | Packing::Rg11b10 | Packing::Rgb9e5,
        ) => {
            return Ok(());
        }
        (_, _, Packing::Rgb10a2) => true,
        (Scalar::Uint, Normalisation::Unorm, Packing::None) => {
            matches!(format.bits, Bits::Eight | Bits::Sixteen)
        }
        _ => false,
    };
    if !is_unorm {
        return Err(
            user_error!("a colour stored as {format:?}, which holds no colour")
                .fix("store it in a float or a unorm format"),
        );
    }
    if range == ColorRange::Overshoot {
        return Err(
            user_error!("a colour past 1 stored as {format:?}, which holds [0, 1] only")
                .fix("store it in a float format"),
        );
    }
    if transfer == Transfer::Linear && format.bits == Bits::Eight && format.packing == Packing::None
    {
        return Err(
            user_error!("a linear colour in 8 bits bands its dark tones")
                .fix("store it in 16 bits, or with the sRGB transfer"),
        );
    }
    Ok(())
}

impl Encoding {
    /// A colour in linear light overshooting 1, its alpha `alpha`: what blends and adds up
    /// right, and what images of `Color` are worked on in (`Stored::working_color`).
    pub const fn linear_color(alpha: AlphaEncoding) -> Encoding {
        Encoding::Color {
            transfer: Transfer::Linear,
            alpha,
            range: ColorRange::Overshoot,
        }
    }

    /// An sRGB colour in [0, 1] with straight alpha: what a PNG holds, and what a shader reading
    /// raw texture bytes sees.
    pub const SRGB_STRAIGHT_IN_RANGE: Encoding = Encoding::Color {
        transfer: Transfer::Srgb,
        alpha: AlphaEncoding::Straight,
        range: ColorRange::InRange,
    };

    /// `Radiance` relative to the reference white, its alpha `alpha`.
    pub const fn relative_radiance(alpha: AlphaEncoding) -> Encoding {
        Encoding::Radiance {
            unit: RadianceUnit::Relative,
            alpha,
        }
    }

    /// The transfer images of `Color` are worked on in (`Stored::working_color`).
    pub const WORKING_COLOR_TRANSFER: Transfer = Transfer::Linear;

    /// How its alpha is stored, for a colour.
    pub fn alpha(&self) -> Option<AlphaEncoding> {
        match self {
            Encoding::Color { alpha, .. } | Encoding::Radiance { alpha, .. } => Some(*alpha),
            _ => None,
        }
    }

    /// Whether it stores an alpha: a colour's straight or premultiplied one.
    pub fn has_alpha(&self) -> bool {
        self.alpha().is_some_and(AlphaEncoding::has_alpha)
    }

    /// Its transfer, for a colour: `Radiance`'s is linear.
    pub fn transfer(&self) -> Option<Transfer> {
        match self {
            Encoding::Color { transfer, .. } => Some(*transfer),
            Encoding::Radiance { .. } => Some(Transfer::Linear),
            _ => None,
        }
    }

    /// What it is measured in, for a colour: a `Color`'s 1 is the reference
    /// white, as it is read as `Radiance` (`Color < Radiance`).
    pub fn radiance_unit(&self) -> Option<RadianceUnit> {
        match self {
            Encoding::Color { .. } => Some(RadianceUnit::Relative),
            Encoding::Radiance { unit, .. } => Some(*unit),
            _ => None,
        }
    }

    /// Whether it holds `Color`s in [0, 1] only. Never `Radiance`.
    pub fn is_in_range(&self) -> bool {
        matches!(
            self,
            Encoding::Color {
                range: ColorRange::InRange,
                ..
            }
        )
    }

    /// Whether data in this encoding, converted into `to`, is clamped into
    /// [0, 1]: an overshoot - a `Color` past 1, or `Radiance` - read where
    /// only [0, 1] is held.
    pub fn is_clamped_into(&self, to: &Encoding) -> bool {
        self.value_type().is_color() && !self.is_in_range() && to.is_in_range()
    }

    /// The same `Color` encoding, holding [0, 1] only: what a reading
    /// into [0, 1] (a tonemap, a clamp) produces. Any other encoding as it is.
    pub fn narrowed_into_range(self) -> Encoding {
        match self {
            Encoding::Color {
                transfer, alpha, ..
            } => Encoding::Color {
                transfer,
                alpha,
                range: ColorRange::InRange,
            },
            other => other,
        }
    }

    /// Whether a value in this encoding is a value in `other`, number for number: the same
    /// encoding, a `Color` in range read as its overshooting twin, or one in linear light as
    /// `Radiance` of the same alpha, measured relative to the reference white
    /// (`Color < Radiance`). Its format aside: whether `other` admits it is the reader's question.
    pub fn holds_as(&self, other: &Encoding) -> bool {
        if self == other {
            return true;
        }
        let Encoding::Color {
            transfer, alpha, ..
        } = *self
        else {
            return false;
        };
        let overshooting = Encoding::Color {
            transfer,
            alpha,
            range: ColorRange::Overshoot,
        };
        let as_light = (transfer == Transfer::Linear).then_some(Encoding::relative_radiance(alpha));
        *other == overshooting || Some(*other) == as_light
    }

    /// Whether a value in this encoding reads as one in `to` with nothing done to its numbers:
    /// it holds as it (`holds_as`), or it is `Radiance` relative to the reference white read as
    /// a linear `Color` overshooting, of the same alpha. A copy between two stored values of
    /// these encodings only rewrites each one's format.
    pub fn reads_unchanged_as(&self, to: &Encoding) -> bool {
        self.holds_as(to)
            || matches!(
                (self, to),
                (
                    Encoding::Radiance {
                        unit: RadianceUnit::Relative,
                        alpha,
                    },
                    Encoding::Color {
                        transfer: Transfer::Linear,
                        alpha: to_alpha,
                        range: ColorRange::Overshoot,
                    },
                ) if alpha == to_alpha
            )
    }

    /// Whether two colour encodings hold a colour with the same transfer and alpha, whatever
    /// their ranges.
    pub fn has_same_transfer_and_alpha(&self, other: &Encoding) -> bool {
        self.transfer() == other.transfer() && self.alpha() == other.alpha()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// By default a colour shows over black what it would over anything,
    /// its light times its alpha: half-transparent sRGB red is linear 0.5,
    /// sRGB 0.735, not 0.5. Dropped, it keeps its straight colour.
    #[test]
    fn removing_alpha_composites_over_black_in_linear_light_unless_dropped() {
        let half_red = [1., 0.5, 0., 0.5];
        assert_eq!(
            AlphaRemoval::default().removed_from(half_red, Transfer::Linear),
            [0.5, 0.25, 0., 1.]
        );
        let [red, green, blue, alpha] =
            AlphaRemoval::default().removed_from(half_red, Transfer::Srgb);
        assert!((red - 0.735).abs() < 1e-3, "{red}");
        assert!((green - 0.361).abs() < 1e-3, "{green}");
        assert_eq!([blue, alpha], [0., 1.]);
        assert_eq!(
            AlphaRemoval::Drop.removed_from(half_red, Transfer::Srgb),
            [1., 0.5, 0., 1.]
        );
    }

    /// Over a white backdrop, transparent black shows white and opaque red
    /// stays red: the backdrop fills what alpha leaves.
    #[test]
    fn compositing_over_a_backdrop_fills_what_alpha_leaves() {
        let white = AlphaRemoval::CompositeOver(Backdrop::new([1., 1., 1.]));
        let shown = white.removed_from([0., 0., 0., 0.], Transfer::Srgb);
        assert!(
            shown.iter().all(|channel| (channel - 1.).abs() < 1e-6),
            "{shown:?}"
        );
        assert_eq!(
            white.removed_from([1., 0., 0., 1.], Transfer::Linear),
            [1., 0., 0., 1.]
        );
    }

    fn linear(range: ColorRange) -> Encoding {
        Encoding::Color {
            transfer: Transfer::Linear,
            alpha: AlphaEncoding::Straight,
            range,
        }
    }

    /// A `Color` in range is its overshooting twin, and in linear light it is `Radiance`; the
    /// other way round needs a clamp, and an sRGB one decoding.
    #[test]
    fn a_colour_in_range_holds_as_its_wider_twins() {
        let (in_range, overshoot) = (linear(ColorRange::InRange), linear(ColorRange::Overshoot));
        let light = Encoding::relative_radiance(AlphaEncoding::Straight);
        assert!(in_range.holds_as(&overshoot));
        assert!(in_range.holds_as(&light));
        assert!(overshoot.holds_as(&light));
        assert!(!overshoot.holds_as(&in_range));
        assert!(!light.holds_as(&overshoot));
        let srgb = Encoding::Color {
            transfer: Transfer::Srgb,
            alpha: AlphaEncoding::Straight,
            range: ColorRange::Overshoot,
        };
        assert!(!srgb.holds_as(&light));
        assert!(light.reads_unchanged_as(&overshoot));
        assert!(!overshoot.reads_unchanged_as(&in_range), "a clamp");
        let nits = Encoding::Radiance {
            unit: RadianceUnit::Nits,
            alpha: AlphaEncoding::Straight,
        };
        assert!(!light.reads_unchanged_as(&nits), "a scale");
    }
}
