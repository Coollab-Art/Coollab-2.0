use super::{Bits, Encoding, Format, Packing, Refusal};
use crate::RadianceToColor;
use serde::{Deserialize, Serialize};
use strum::IntoEnumIterator;
use utils::{Error, Result, user_error};

/// Which colours of an RGB space an encoding holds: a promise its producer makes of every
/// channel. A unorm format holds [0, 1] only, so only an `InRange` colour sits in one
/// (`Encoding::admits`). Oklab and OkLCh make none: no gamut is guaranteed there. See
/// `271-Color and Radiance.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ColorRange {
    /// [0, 1] only, as its producer promises (a tonemapped render, a PNG): what a unorm format
    /// holds, and what a float one may too.
    InRange,
    /// Past 1 too (additive accumulation, a feedback buffer, a colour converted from Oklab).
    /// Read where only [0, 1] is, it is clamped by the compiler.
    Overshoot,
}

/// What `Radiance` is measured in. See `271-Color and Radiance.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, strum::EnumIter)]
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

/// The space a colour's three channels are coordinates in, each converting to and from linear
/// sRGB (`ColorSpaceId::to_linear_srgb`). A space has no alpha: how a colour holds one is its
/// `AlphaEncoding`'s, premultiplied scaling its space's non-periodic axes (`Encoding::axes`). The
/// range is a promise of the RGB spaces only (`ColorRange`). See `335-Colour Spaces.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ColorSpace {
    /// Linear light in Rec. 709 primaries, where colours blend and add up.
    LinearSrgb { range: ColorRange },
    /// sRGB's curve over linear sRGB: what a picker shows and a PNG stores.
    Srgb { range: ColorRange },
    /// Bjorn Ottosson's Oklab, its lightness, then its a and b axes: a space where a colour
    /// halfway between two looks halfway.
    Oklab,
    /// Oklab in polar coordinates: its lightness, its chroma, and its hue in degrees.
    OkLCh,
}

/// A [`ColorSpace`] by its name alone, without the range an RGB space promises: what a file
/// declares (the Brick key `space`), and the options of a `ColorSpace` Enum input, in order -
/// both spelled by its option's id ([`Self::option_id`]).
#[derive(
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Debug,
    Serialize,
    Deserialize,
    strum::EnumIter,
)]
#[serde(try_from = "String", into = "&'static str")]
pub enum ColorSpaceId {
    LinearSrgb,
    Srgb,
    Oklab,
    OkLCh,
}

impl ColorSpace {
    pub const fn id(self) -> ColorSpaceId {
        match self {
            ColorSpace::LinearSrgb { .. } => ColorSpaceId::LinearSrgb,
            ColorSpace::Srgb { .. } => ColorSpaceId::Srgb,
            ColorSpace::Oklab => ColorSpaceId::Oklab,
            ColorSpace::OkLCh => ColorSpaceId::OkLCh,
        }
    }

    /// What it promises of its channels, for an RGB space.
    pub const fn range(self) -> Option<ColorRange> {
        match self {
            ColorSpace::LinearSrgb { range } | ColorSpace::Srgb { range } => Some(range),
            ColorSpace::Oklab | ColorSpace::OkLCh => None,
        }
    }

    /// It, an RGB space promising `range`: a Lab space as it is.
    pub const fn with_range(self, range: ColorRange) -> ColorSpace {
        match self {
            ColorSpace::LinearSrgb { .. } => ColorSpace::LinearSrgb { range },
            ColorSpace::Srgb { .. } => ColorSpace::Srgb { range },
            ColorSpace::Oklab => ColorSpace::Oklab,
            ColorSpace::OkLCh => ColorSpace::OkLCh,
        }
    }
}

impl schemars::JsonSchema for ColorSpaceId {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "ColorSpaceId".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        let ids: Vec<&str> = ColorSpaceId::iter().map(ColorSpaceId::option_id).collect();
        schemars::json_schema!({"type": "string", "enum": ids})
    }
}

impl ColorSpaceId {
    /// The space it names, an RGB one holding past [0, 1]: what code reading a colour in it
    /// declares, as it may compute anything.
    pub const fn overshooting(self) -> ColorSpace {
        self.with_range(ColorRange::Overshoot)
    }

    /// The space it names, an RGB one promising `range`.
    pub const fn with_range(self, range: ColorRange) -> ColorSpace {
        match self {
            ColorSpaceId::LinearSrgb => ColorSpace::LinearSrgb { range },
            ColorSpaceId::Srgb => ColorSpace::Srgb { range },
            ColorSpaceId::Oklab => ColorSpace::Oklab,
            ColorSpaceId::OkLCh => ColorSpace::OkLCh,
        }
    }

    /// The id of its option in a `ColorSpace` Enum (`slots::DeclaredValueType::ColorSpace`).
    pub fn option_id(self) -> &'static str {
        match self {
            ColorSpaceId::LinearSrgb => "linear_srgb",
            ColorSpaceId::Srgb => "srgb",
            ColorSpaceId::Oklab => "oklab",
            ColorSpaceId::OkLCh => "oklch",
        }
    }

    /// Its name for a user, in a `ColorSpace` Enum's dropdown.
    pub fn display_name(self) -> &'static str {
        match self {
            ColorSpaceId::LinearSrgb => "Linear sRGB",
            ColorSpaceId::Srgb => "sRGB",
            ColorSpaceId::Oklab => "Oklab",
            ColorSpaceId::OkLCh => "OkLCh",
        }
    }

    /// The straight colour `channels`, in this space, in linear sRGB, as `encoding_conversion.wgsl`
    /// converts it.
    pub fn to_linear_srgb(self, channels: [f32; 3]) -> [f32; 3] {
        match self {
            ColorSpaceId::LinearSrgb => channels,
            ColorSpaceId::Srgb => channels.map(srgb_channel_to_linear),
            ColorSpaceId::Oklab => linear_srgb_from_oklab(channels),
            ColorSpaceId::OkLCh => linear_srgb_from_oklab(oklab_from_oklch(channels)),
        }
    }

    /// The straight linear sRGB colour `linear` in this space, as `encoding_conversion.wgsl`
    /// converts it.
    pub fn from_linear_srgb(self, linear: [f32; 3]) -> [f32; 3] {
        match self {
            ColorSpaceId::LinearSrgb => linear,
            ColorSpaceId::Srgb => linear.map(srgb_channel_from_linear),
            ColorSpaceId::Oklab => oklab_from_linear_srgb(linear),
            ColorSpaceId::OkLCh => oklch_from_oklab(oklab_from_linear_srgb(linear)),
        }
    }
}

impl From<ColorSpaceId> for &'static str {
    fn from(space: ColorSpaceId) -> Self {
        space.option_id()
    }
}

impl TryFrom<String> for ColorSpaceId {
    type Error = Error;
    fn try_from(option_id: String) -> Result<Self> {
        ColorSpaceId::iter()
            .find(|space| space.option_id() == option_id)
            .ok_or_else(|| {
                let ids: Vec<&str> = ColorSpaceId::iter().map(ColorSpaceId::option_id).collect();
                user_error!("`{option_id}` is no colour space")
                    .fix(format!("write one of {}", ids.join(", ")))
            })
    }
}

/// An sRGB channel in linear light, as `encoding_conversion.wgsl` decodes it.
pub fn srgb_channel_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

/// A channel in linear light with sRGB's curve, as `encoding_conversion.wgsl` encodes it.
pub fn srgb_channel_from_linear(linear: f32) -> f32 {
    if linear <= 0.0031308 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1. / 2.4) - 0.055
    }
}

/// Oklab's matrices, rows as `encoding_conversion.wgsl` writes them: linear sRGB to LMS, the cube
/// roots of LMS to Lab, and back.
#[expect(
    clippy::excessive_precision,
    reason = "Oklab's published digits, as the WGSL writes them"
)]
mod oklab_matrices {
    pub(super) const LINEAR_SRGB_TO_LMS: [[f32; 3]; 3] = [
        [0.4122214708, 0.5363325363, 0.0514459929],
        [0.2119034982, 0.6806995451, 0.1073969566],
        [0.0883024619, 0.2817188376, 0.6299787005],
    ];
    pub(super) const LMS_ROOTS_TO_OKLAB: [[f32; 3]; 3] = [
        [0.2104542553, 0.7936177850, -0.0040720468],
        [1.9779984951, -2.4285922050, 0.4505937099],
        [0.0259040371, 0.7827717662, -0.8086757660],
    ];
    pub(super) const OKLAB_TO_LMS_ROOTS: [[f32; 3]; 3] = [
        [1.0, 0.3963377774, 0.2158037573],
        [1.0, -0.1055613458, -0.0638541728],
        [1.0, -0.0894841775, -1.2914855480],
    ];
    pub(super) const LMS_TO_LINEAR_SRGB: [[f32; 3]; 3] = [
        [4.0767416621, -3.3077115913, 0.2309699292],
        [-1.2684380046, 2.6097574011, -0.3413193965],
        [-0.0041960863, -0.7034186147, 1.7076147010],
    ];
}
use oklab_matrices::{
    LINEAR_SRGB_TO_LMS, LMS_ROOTS_TO_OKLAB, LMS_TO_LINEAR_SRGB, OKLAB_TO_LMS_ROOTS,
};

fn times(matrix: &[[f32; 3]; 3], vector: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * vector[0] + row[1] * vector[1] + row[2] * vector[2])
}

/// Defined beyond the sRGB gamut and past white too: the cube root keeps each channel's sign.
pub fn oklab_from_linear_srgb(linear: [f32; 3]) -> [f32; 3] {
    let lms = times(&LINEAR_SRGB_TO_LMS, linear);
    // `cbrt`, not WGSL's `sign * pow(abs, 1/3)`: they agree to a rounding.
    times(&LMS_ROOTS_TO_OKLAB, lms.map(f32::cbrt))
}

pub fn linear_srgb_from_oklab(lab: [f32; 3]) -> [f32; 3] {
    let roots = times(&OKLAB_TO_LMS_ROOTS, lab);
    times(&LMS_TO_LINEAR_SRGB, roots.map(|root| root * root * root))
}

/// The hue in degrees, in [0, 360): 0 for a grey, a chroma below
/// [`GREY_CHROMA`].
pub fn oklch_from_oklab([lightness, a, b]: [f32; 3]) -> [f32; 3] {
    let chroma = a.hypot(b);
    if chroma < GREY_CHROMA {
        return [lightness, chroma, 0.];
    }
    [lightness, chroma, b.atan2(a).to_degrees().rem_euclid(360.)]
}

/// The chroma under which a colour is a grey, its hue 0: an sRGB grey reaches
/// Oklab with an a and b of about 1e-7, whose angle is rounding noise, and
/// `atan2(0, 0)` is undefined on a GPU. `texel_to_oklch`, in WGSL, mirrors it.
pub const GREY_CHROMA: f32 = 1e-5;

pub fn oklab_from_oklch([lightness, chroma, hue]: [f32; 3]) -> [f32; 3] {
    let (sine, cosine) = hue.to_radians().sin_cos();
    [lightness, chroma * cosine, chroma * sine]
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
    pub const fn has_alpha(self) -> bool {
        match self {
            AlphaEncoding::Straight | AlphaEncoding::Premultiplied => true,
            AlphaEncoding::Opaque => false,
        }
    }
}

/// How a colour with alpha loses it, for a reader of colours without (`AlphaEncoding::Opaque`),
/// as the reader declares (`ColorAccepts::alpha_removal`). Either way its alpha becomes 1.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, schemars::JsonSchema)]
pub enum AlphaRemoval {
    /// What it shows over black: its light times its alpha, in linear light, where a colour is
    /// filtered. Transparent pixels turn black, as an opaque window shows them.
    #[default]
    CompositeOverBlack,
    /// Its straight colour, as it is even where alpha is 0: for a reader that says its alpha means
    /// nothing (a glTF material in OPAQUE mode).
    Drop,
}

/// Reads the shape earlier releases wrote too: `CompositeOver` a backdrop of any colour, which
/// composites over black since compositing over a colour was removed.
impl<'de> Deserialize<'de> for AlphaRemoval {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        enum Written {
            CompositeOverBlack,
            Drop,
            CompositeOver(serde::de::IgnoredAny),
        }
        Ok(match Written::deserialize(deserializer)? {
            Written::CompositeOverBlack | Written::CompositeOver(_) => {
                AlphaRemoval::CompositeOverBlack
            }
            Written::Drop => AlphaRemoval::Drop,
        })
    }
}

/// How a colour converted into an encoding that can't hold all of it loses
/// what doesn't fit, as its reader declares.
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

impl AlphaRemoval {
    /// `color`, straight in `space`, without its alpha: its alpha is 1.
    pub fn removed_from(
        self,
        [red, green, blue, alpha]: [f32; 4],
        space: ColorSpaceId,
    ) -> [f32; 4] {
        match self {
            AlphaRemoval::CompositeOverBlack => {
                let linear = space.to_linear_srgb([red, green, blue]);
                let [red, green, blue] =
                    space.from_linear_srgb(linear.map(|channel| channel * alpha));
                [red, green, blue, 1.]
            }
            AlphaRemoval::Drop => [red, green, blue, 1.],
        }
    }

    pub fn is_composite(self) -> bool {
        match self {
            AlphaRemoval::CompositeOverBlack => true,
            AlphaRemoval::Drop => false,
        }
    }
}

/// Why `format` doesn't hold a colour of `space` and `alpha` (`Encoding::admits`), if it doesn't:
/// a float format holds any; a unorm one, packed or not, an RGB colour in [0, 1] only, never a
/// linear one in 8 bits, which band its dark tones; the packed unsigned floats an RGB overshoot
/// too, but no alpha. Oklab and OkLCh only a float one: their axes are signed or periodic.
pub(super) const fn color_refusal(
    space: ColorSpace,
    alpha: AlphaEncoding,
    format: &Format,
) -> Option<Refusal> {
    if format.is_float() {
        return None;
    }
    let range = match space.range() {
        Some(range) => range,
        None => {
            return Some(Refusal {
                why: "its axes are signed or periodic, which only floats hold",
                fix: "store it as floats",
            });
        }
    };
    if format.is_packed_unsigned_float() {
        if alpha.has_alpha() {
            return Some(Refusal {
                why: "it holds no alpha",
                fix: "store it in a format with an alpha channel",
            });
        }
        return None;
    }
    if !format.holds_unit_fractions() {
        return Some(Refusal {
            why: "it holds no colour",
            fix: "store it in a float or a unorm format",
        });
    }
    if matches!(range, ColorRange::Overshoot) {
        return Some(Refusal {
            why: "it holds [0, 1] only, and the colour goes past 1",
            fix: "store it in a float format",
        });
    }
    if matches!(space, ColorSpace::LinearSrgb { .. })
        && matches!(format.bits, Bits::Eight)
        && matches!(format.packing, Packing::None)
    {
        return Some(Refusal {
            why: "a linear colour in 8 bits bands its dark tones",
            fix: "store it in 16 bits, or in sRGB",
        });
    }
    None
}

impl Encoding {
    /// A colour in linear sRGB overshooting 1, its alpha `alpha`: what blends and adds up right.
    pub const fn linear_color(alpha: AlphaEncoding) -> Encoding {
        Encoding::color(
            ColorSpace::LinearSrgb {
                range: ColorRange::Overshoot,
            },
            alpha,
        )
    }

    pub const fn color(space: ColorSpace, alpha: AlphaEncoding) -> Encoding {
        Encoding::Color { space, alpha }
    }

    /// An sRGB colour in [0, 1] with straight alpha: what a PNG holds, and what a shader reading
    /// raw texture bytes sees.
    pub const SRGB_STRAIGHT_IN_RANGE: Encoding = Encoding::Color {
        space: ColorSpace::Srgb {
            range: ColorRange::InRange,
        },
        alpha: AlphaEncoding::Straight,
    };

    /// `Radiance` relative to the reference white, its alpha `alpha`.
    pub const fn relative_radiance(alpha: AlphaEncoding) -> Encoding {
        Encoding::Radiance {
            unit: RadianceUnit::Relative,
            alpha,
        }
    }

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

    /// It with its alpha held as `alpha`, for a colour; itself for any other ValueType.
    pub fn with_alpha(self, alpha: AlphaEncoding) -> Encoding {
        match self {
            Encoding::Color { space, .. } => Encoding::Color { space, alpha },
            Encoding::Radiance { unit, .. } => Encoding::Radiance { unit, alpha },
            encoding => encoding,
        }
    }

    /// Its space, for a colour: `Radiance`'s is linear sRGB, overshooting.
    pub fn color_space(&self) -> Option<ColorSpace> {
        match self {
            Encoding::Color { space, .. } => Some(*space),
            Encoding::Radiance { .. } => Some(ColorSpace::LinearSrgb {
                range: ColorRange::Overshoot,
            }),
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

    /// Whether it holds `Color`s in [0, 1] only: an RGB space's promise. Never `Radiance`, nor a
    /// colour in Oklab or OkLCh.
    pub fn is_in_range(&self) -> bool {
        matches!(self, Encoding::Color { space, .. } if space.range() == Some(ColorRange::InRange))
    }

    /// Whether data in this encoding, converted into `to`, is clamped into
    /// [0, 1]: an overshoot - a `Color` past 1, one in a space promising nothing, or `Radiance` -
    /// read where only [0, 1] is held.
    pub fn is_clamped_into(&self, to: &Encoding) -> bool {
        self.value_type().is_color() && !self.is_in_range() && to.is_in_range()
    }

    /// The same `Color` encoding, holding [0, 1] only: what a reading
    /// into [0, 1] (a tonemap, a clamp) produces. Any other encoding as it is, a colour of a
    /// space promising nothing included.
    pub fn narrowed_into_range(self) -> Encoding {
        match self {
            Encoding::Color { space, alpha } => Encoding::Color {
                space: space.with_range(ColorRange::InRange),
                alpha,
            },
            other => other,
        }
    }

    /// Whether a value in this encoding is a value in `other`, number for number: the same
    /// encoding, a `Color` in range read as its overshooting twin, or one in linear sRGB as
    /// `Radiance` of the same alpha, measured relative to the reference white
    /// (`Color < Radiance`). Its format aside: whether `other` admits it is the reader's question.
    pub fn holds_as(&self, other: &Encoding) -> bool {
        if self == other {
            return true;
        }
        let Encoding::Color { space, alpha } = *self else {
            return false;
        };
        let overshooting = Encoding::Color {
            space: space.with_range(ColorRange::Overshoot),
            alpha,
        };
        let as_light =
            (space.id() == ColorSpaceId::LinearSrgb).then_some(Encoding::relative_radiance(alpha));
        *other == overshooting || Some(*other) == as_light
    }

    /// Whether a value in this encoding reads as one in `to` with nothing done to its numbers:
    /// it holds as it (`holds_as`), or it is `Radiance` relative to the reference white read as
    /// a linear sRGB `Color` overshooting, of the same alpha. A copy between two stored values of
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
                        space: ColorSpace::LinearSrgb {
                            range: ColorRange::Overshoot
                        },
                        alpha: to_alpha,
                    },
                ) if alpha == to_alpha
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The schema an agent writes a colour space by, written by hand, lists every space as serde
    /// writes it.
    #[test]
    fn the_schema_of_a_colour_space_lists_what_serde_writes() {
        let schema = schemars::schema_for!(ColorSpaceId);
        let listed = schema
            .get("enum")
            .and_then(|listed| listed.as_array())
            .unwrap();
        for space in ColorSpaceId::iter() {
            let written = serde_json::to_value(space).unwrap();
            assert!(listed.contains(&written), "{written}");
        }
    }

    /// By default a colour shows over black what it would over anything,
    /// its light times its alpha: half-transparent sRGB red is linear 0.5,
    /// sRGB 0.735, not 0.5. Dropped, it keeps its straight colour.
    #[test]
    fn removing_alpha_composites_over_black_in_linear_light_unless_dropped() {
        let half_red = [1., 0.5, 0., 0.5];
        assert_eq!(
            AlphaRemoval::default().removed_from(half_red, ColorSpaceId::LinearSrgb),
            [0.5, 0.25, 0., 1.]
        );
        let [red, green, blue, alpha] =
            AlphaRemoval::default().removed_from(half_red, ColorSpaceId::Srgb);
        assert!((red - 0.735).abs() < 1e-3, "{red}");
        assert!((green - 0.361).abs() < 1e-3, "{green}");
        assert_eq!([blue, alpha], [0., 1.]);
        assert_eq!(
            AlphaRemoval::Drop.removed_from(half_red, ColorSpaceId::Srgb),
            [1., 0.5, 0., 1.]
        );
    }

    /// What earlier releases wrote reads back: compositing over any colour composites over black,
    /// since compositing over a colour was removed.
    #[test]
    fn an_alpha_removal_reads_the_shapes_earlier_releases_wrote() {
        let read = |json: &str| serde_json::from_str::<AlphaRemoval>(json).unwrap();
        assert_eq!(
            read(r#"{"CompositeOver":{"red":1.0,"green":0.5,"blue":0.0}}"#),
            AlphaRemoval::CompositeOverBlack
        );
        assert_eq!(read(r#""Drop""#), AlphaRemoval::Drop);
        let written = serde_json::to_string(&AlphaRemoval::CompositeOverBlack).unwrap();
        assert_eq!(read(&written), AlphaRemoval::CompositeOverBlack);
    }

    fn linear(range: ColorRange) -> Encoding {
        Encoding::color(ColorSpace::LinearSrgb { range }, AlphaEncoding::Straight)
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
        let srgb = Encoding::color(
            ColorSpace::Srgb {
                range: ColorRange::Overshoot,
            },
            AlphaEncoding::Straight,
        );
        assert!(!srgb.holds_as(&light));
        assert!(light.reads_unchanged_as(&overshoot));
        assert!(!overshoot.reads_unchanged_as(&in_range), "a clamp");
        let nits = Encoding::Radiance {
            unit: RadianceUnit::Nits,
            alpha: AlphaEncoding::Straight,
        };
        assert!(!light.reads_unchanged_as(&nits), "a scale");
    }

    /// Every space converts linear sRGB there and back, a colour beyond the gamut and past
    /// white included.
    #[test]
    fn every_space_round_trips_through_linear_srgb() {
        let colours = [
            [0.2, 0.5, 0.9],
            [1.5, -0.1, 0.3],
            [0., 0., 0.],
            [1., 1., 1.],
        ];
        for space in ColorSpaceId::iter() {
            for colour in colours {
                let back = space.to_linear_srgb(space.from_linear_srgb(colour));
                for (channel, expected) in back.iter().zip(colour) {
                    assert!(
                        (channel - expected).abs() < 1e-4,
                        "{space:?}: {colour:?} came back {back:?}"
                    );
                }
            }
        }
    }

    /// Oklab's white has a lightness of 1 and no chroma; OkLCh's hue is in degrees, in
    /// [0, 360).
    #[test]
    fn oklab_and_oklch_are_as_published() {
        let [lightness, a, b] = ColorSpaceId::Oklab.from_linear_srgb([1., 1., 1.]);
        assert!((lightness - 1.).abs() < 1e-4 && a.abs() < 1e-4 && b.abs() < 1e-4);
        let [_, chroma, hue] = ColorSpaceId::OkLCh.from_linear_srgb([0., 0., 1.]);
        assert!(chroma > 0.3, "{chroma}");
        assert!((0. ..360.).contains(&hue), "{hue}");
        // Blue's hue is about 264 degrees.
        assert!((hue - 264.).abs() < 1., "{hue}");
    }
}
