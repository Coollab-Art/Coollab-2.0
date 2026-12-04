use super::{Encoding, FloatWidth, NormalizedWidth};
use crate::RadianceToColor;
use serde::{Deserialize, Serialize};
use utils::{FloatBits, OptionExt, Result, ResultExt, internal_error, user_error};

/// How a `Color` is stored: a unorm width holds [0, 1], a float one
/// says whether it holds more. See `271-Color and Radiance.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ColorStorage {
    U8,
    U16,
    Float {
        width: FloatWidth,
        range: ColorRange,
    },
}

/// Which `Color`s a float encoding holds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ColorRange {
    /// [0, 1] only, as its producer promises (a tonemapped render, a 16-bit
    /// PNG decoded to floats): what a unorm width would hold, in a float.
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

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ColorSpace {
    Srgb,
    LinearSrgb,
}

impl ColorSpace {
    /// A channel of this space in linear light, as `encoding_conversion.wgsl`
    /// decodes it.
    pub fn channel_to_linear(self, channel: f32) -> f32 {
        match self {
            ColorSpace::Srgb if channel <= 0.04045 => channel / 12.92,
            ColorSpace::Srgb => ((channel + 0.055) / 1.055).powf(2.4),
            ColorSpace::LinearSrgb => channel,
        }
    }

    /// A channel in linear light encoded in this space, as
    /// `encoding_conversion.wgsl` encodes it.
    pub fn channel_from_linear(self, linear: f32) -> f32 {
        match self {
            ColorSpace::Srgb if linear <= 0.0031308 => linear * 12.92,
            ColorSpace::Srgb => 1.055 * linear.powf(1. / 2.4) - 0.055,
            ColorSpace::LinearSrgb => linear,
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
/// sRGB (`ColorValue::ENCODING`'s space). Compared and hashed by its bits,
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
            .map(|channel| ColorSpace::Srgb.channel_to_linear(channel))
    }

    pub fn channels(self) -> [f32; 3] {
        [self.red.0, self.green.0, self.blue.0]
    }
}

impl AlphaRemoval {
    /// `color`, straight in `space`, without its alpha: its alpha is 1.
    pub fn removed_from(self, [red, green, blue, alpha]: [f32; 4], space: ColorSpace) -> [f32; 4] {
        match self {
            AlphaRemoval::CompositeOver(backdrop) => {
                let [behind_red, behind_green, behind_blue] = backdrop.in_linear_light();
                let composited = |channel, behind: f32| {
                    space.channel_from_linear(
                        space.channel_to_linear(channel) * alpha + behind * (1. - alpha),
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

impl Encoding {
    /// A colour in linear light, in 32-bit floats overshooting 1, its alpha
    /// `alpha`: as exact as any image it is converted from, what blends and
    /// adds up right.
    pub const fn linear_float_color(alpha: AlphaEncoding) -> Encoding {
        Encoding::Color {
            storage: ColorStorage::float(FloatWidth::F32, ColorRange::Overshoot),
            space: ColorSpace::LinearSrgb,
            alpha,
        }
    }

    /// An 8-bit sRGB colour with premultiplied alpha: what egui blends.
    pub const SRGB_U8_PREMULTIPLIED: Encoding = Encoding::Color {
        storage: ColorStorage::U8,
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Premultiplied,
    };
    /// An 8-bit sRGB colour with straight alpha: what a PNG holds, and what a
    /// shader reading raw texture bytes sees.
    pub const SRGB_U8_STRAIGHT: Encoding = Encoding::Color {
        storage: ColorStorage::U8,
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Straight,
    };
    /// sRGB in [0, 1] as `f64`s, without alpha: a Table's colour column.
    pub const SRGB_F64_OPAQUE: Encoding = Encoding::Color {
        storage: ColorStorage::float(FloatWidth::F64, ColorRange::InRange),
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Opaque,
    };
    /// sRGB in [0, 1] as `f64`s, with straight alpha: a Table's colour
    /// column.
    pub const SRGB_F64_STRAIGHT: Encoding = Encoding::Color {
        storage: ColorStorage::float(FloatWidth::F64, ColorRange::InRange),
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Straight,
    };

    /// A `Color` stored as given. Refuses a linear one in 8 bits, which
    /// bands its dark tones.
    pub fn color(
        space: ColorSpace,
        alpha: AlphaEncoding,
        storage: ColorStorage,
    ) -> Result<Encoding> {
        if space == ColorSpace::LinearSrgb && storage == ColorStorage::U8 {
            return Err(
                user_error!("a linear colour in 8 bits bands its dark tones")
                    .fix("store it in 16 bits, or as sRGB"),
            );
        }
        Ok(Encoding::Color {
            storage,
            space,
            alpha,
        })
    }

    /// The `Color` encoding a shader renders the images into: the widest
    /// storage, a float one overshooting. Errs (internal) on none, a
    /// non-`Color`, or encodings disagreeing on their space or alpha. See
    /// `294-Declared Image Kinds and the Encoding Join.md`.
    pub fn join(encodings: impl IntoIterator<Item = Encoding>) -> Result<Encoding> {
        let mut joined: Option<(ColorStorage, ColorSpace, AlphaEncoding)> = None;
        for encoding in encodings {
            let Encoding::Color {
                storage,
                space,
                alpha,
            } = encoding
            else {
                return Err(internal_error!(
                    "joining {encoding:?}: only `Color` encodings join"
                ));
            };
            joined = Some(match joined {
                None => (storage, space, alpha),
                Some((joined_storage, joined_space, joined_alpha)) => {
                    if (space, alpha) != (joined_space, joined_alpha) {
                        return Err(internal_error!(
                            "joining {encoding:?} with {joined_space:?} and {joined_alpha:?}: joined encodings agree on their space and alpha"
                        ));
                    }
                    (wider_storage(joined_storage, storage), space, alpha)
                }
            });
        }
        let (storage, space, alpha) = joined.internal_context("joining no encoding")?;
        let storage = match storage {
            ColorStorage::Float { width, .. } => ColorStorage::float(width, ColorRange::Overshoot),
            ColorStorage::U8 | ColorStorage::U16 => storage,
        };
        Encoding::color(space, alpha, storage).internal_context("joining colour encodings")
    }

    /// The space images of `Color` are worked on in (`working_color`).
    pub const WORKING_COLOR_SPACE: ColorSpace = ColorSpace::LinearSrgb;
    /// The storage images of `Color` are worked on in (`working_color`).
    pub const WORKING_COLOR_STORAGE: ColorStorage =
        ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot);
    /// The width images of `Radiance` are worked on in (`working_radiance`).
    pub const WORKING_RADIANCE_WIDTH: FloatWidth = FloatWidth::F16;

    /// The encoding images of `Color` are worked on in: linear, in 16-bit
    /// floats, overshooting.
    pub const fn working_color(alpha: AlphaEncoding) -> Encoding {
        Encoding::Color {
            storage: Self::WORKING_COLOR_STORAGE,
            space: Self::WORKING_COLOR_SPACE,
            alpha,
        }
    }

    /// The encoding images of `Radiance` are worked on in: 16-bit floats.
    pub const fn working_radiance(alpha: AlphaEncoding) -> Encoding {
        Encoding::radiance(Self::WORKING_RADIANCE_WIDTH, RadianceUnit::Relative, alpha)
    }

    /// `Radiance` stored as given: always linear, in a float width.
    pub const fn radiance(width: FloatWidth, unit: RadianceUnit, alpha: AlphaEncoding) -> Encoding {
        Encoding::Radiance { width, unit, alpha }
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

    /// Its colour space, for a colour: `Radiance`'s is linear.
    pub fn color_space(&self) -> Option<ColorSpace> {
        match self {
            Encoding::Color { space, .. } => Some(*space),
            Encoding::Radiance { .. } => Some(ColorSpace::LinearSrgb),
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

    /// Whether it holds `Color`s in [0, 1] only: a unorm width, or a
    /// float one its producer promises in range. Never `Radiance`.
    pub fn is_in_range(&self) -> bool {
        match self {
            Encoding::Color { storage, .. } => storage.is_in_range(),
            _ => false,
        }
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
                storage,
                space,
                alpha,
            } => Encoding::Color {
                storage: ColorStorage::new(storage.width(), ColorRange::InRange),
                space,
                alpha,
            },
            other => other,
        }
    }

    /// Whether data in this encoding is data in `other`, bit for bit: the
    /// same encoding, a `Color` in range in the overshooting twin of its
    /// float encoding, or one in linear light as `Radiance` of the same float
    /// width and alpha, measured relative to the reference white
    /// (`Color < Radiance`).
    pub fn holds_as(&self, other: &Encoding) -> bool {
        if self == other {
            return true;
        }
        let Encoding::Color {
            storage: ColorStorage::Float { width, .. },
            space,
            alpha,
        } = *self
        else {
            return false;
        };
        let overshooting = Encoding::Color {
            storage: ColorStorage::float(width, ColorRange::Overshoot),
            space,
            alpha,
        };
        let as_light = (space == ColorSpace::LinearSrgb).then_some(Encoding::Radiance {
            width,
            unit: RadianceUnit::Relative,
            alpha,
        });
        *other == overshooting || Some(*other) == as_light
    }

    /// Whether two colour encodings hold a colour in the same space and
    /// alpha, whatever their widths.
    pub fn has_same_space_and_alpha(&self, other: &Encoding) -> bool {
        self.color_space() == other.color_space() && self.alpha() == other.alpha()
    }

    /// How a colour is stored: `Radiance`'s overshoots.
    pub fn color_storage(&self) -> Option<ColorStorage> {
        match self {
            Encoding::Color { storage, .. } => Some(*storage),
            Encoding::Radiance { width, .. } => {
                Some(ColorStorage::float(*width, ColorRange::Overshoot))
            }
            Encoding::Number(_)
            | Encoding::Integer(_)
            | Encoding::Normalized(_)
            | Encoding::SignedNormalized(_)
            | Encoding::Bool(_)
            | Encoding::Text
            | Encoding::RichText
            | Encoding::Path
            | Encoding::Enum
            | Encoding::Event(_)
            | Encoding::Angle { .. }
            | Encoding::Length { .. }
            | Encoding::SignedDistance(_)
            | Encoding::Position2D { .. }
            | Encoding::Position3D { .. }
            | Encoding::Displacement2D { .. }
            | Encoding::Displacement3D { .. }
            | Encoding::Direction2D(_)
            | Encoding::Direction3D { .. }
            | Encoding::Rotation2D { .. }
            | Encoding::Rotation3D(_)
            | Encoding::Frequency(_)
            | Encoding::Size2D { .. }
            | Encoding::ImageSize(_)
            | Encoding::TimePoint(_)
            | Encoding::Duration(_)
            | Encoding::Date
            | Encoding::Depth(_)
            | Encoding::RelativeDepth(_)
            | Encoding::ImageEncoding
            | Encoding::Vector2(_)
            | Encoding::Vector3(_)
            | Encoding::Vector4(_)
            | Encoding::IntVector2(_)
            | Encoding::IntVector3(_)
            | Encoding::IntVector4(_)
            | Encoding::Matrix3(_)
            | Encoding::Matrix4(_) => None,
        }
    }
}

/// The wider of two storages, for `Encoding::join`: a float beats a unorm,
/// 16 bits beat 8. A float's range is the join's to set.
fn wider_storage(first: ColorStorage, second: ColorStorage) -> ColorStorage {
    match (first, second) {
        (
            ColorStorage::Float {
                width: first,
                range,
            },
            ColorStorage::Float { width: second, .. },
        ) => ColorStorage::float(first.max(second), range),
        (float @ ColorStorage::Float { .. }, ColorStorage::U8 | ColorStorage::U16)
        | (ColorStorage::U8 | ColorStorage::U16, float @ ColorStorage::Float { .. }) => float,
        (ColorStorage::U16, ColorStorage::U8 | ColorStorage::U16)
        | (ColorStorage::U8, ColorStorage::U16) => ColorStorage::U16,
        (ColorStorage::U8, ColorStorage::U8) => ColorStorage::U8,
    }
}

impl ColorStorage {
    pub const fn float(width: FloatWidth, range: ColorRange) -> Self {
        ColorStorage::Float { width, range }
    }

    /// A float `width` holding `range`; a unorm one holds [0, 1] whatever
    /// is asked.
    pub fn new(width: NormalizedWidth, range: ColorRange) -> Self {
        let width = match width {
            NormalizedWidth::U8 => return ColorStorage::U8,
            NormalizedWidth::U16 => return ColorStorage::U16,
            NormalizedWidth::F16 => FloatWidth::F16,
            NormalizedWidth::F32 => FloatWidth::F32,
            NormalizedWidth::F64 => FloatWidth::F64,
        };
        ColorStorage::Float { width, range }
    }

    /// How each channel is stored, its range aside.
    pub fn width(self) -> NormalizedWidth {
        match self {
            ColorStorage::U8 => NormalizedWidth::U8,
            ColorStorage::U16 => NormalizedWidth::U16,
            ColorStorage::Float { width, .. } => width.as_normalized(),
        }
    }

    /// Whether it holds [0, 1] only.
    pub fn is_in_range(self) -> bool {
        match self {
            ColorStorage::U8 | ColorStorage::U16 => true,
            ColorStorage::Float { range, .. } => range == ColorRange::InRange,
        }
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
            AlphaRemoval::default().removed_from(half_red, ColorSpace::LinearSrgb),
            [0.5, 0.25, 0., 1.]
        );
        let [red, green, blue, alpha] =
            AlphaRemoval::default().removed_from(half_red, ColorSpace::Srgb);
        assert!((red - 0.735).abs() < 1e-3, "{red}");
        assert!((green - 0.361).abs() < 1e-3, "{green}");
        assert_eq!([blue, alpha], [0., 1.]);
        assert_eq!(
            AlphaRemoval::Drop.removed_from(half_red, ColorSpace::Srgb),
            [1., 0.5, 0., 1.]
        );
    }

    /// Over a white backdrop, transparent black shows white and opaque red
    /// stays red: the backdrop fills what alpha leaves.
    #[test]
    fn compositing_over_a_backdrop_fills_what_alpha_leaves() {
        let white = AlphaRemoval::CompositeOver(Backdrop::new([1., 1., 1.]));
        let shown = white.removed_from([0., 0., 0., 0.], ColorSpace::Srgb);
        assert!(
            shown.iter().all(|channel| (channel - 1.).abs() < 1e-6),
            "{shown:?}"
        );
        assert_eq!(
            white.removed_from([1., 0., 0., 1.], ColorSpace::LinearSrgb),
            [1., 0., 0., 1.]
        );
    }

    fn color(space: ColorSpace, width: NormalizedWidth, range: ColorRange) -> Result<Encoding> {
        Encoding::color(
            space,
            AlphaEncoding::Straight,
            ColorStorage::new(width, range),
        )
    }

    fn radiance_f16() -> Encoding {
        Encoding::radiance(
            FloatWidth::F16,
            RadianceUnit::Relative,
            AlphaEncoding::Straight,
        )
    }

    /// The join is the widest storage, 16 bits beating 8, and a float one
    /// always overshoots, though every input holds [0, 1]: a shader may write
    /// past 1.
    #[test]
    fn a_join_is_the_widest_storage_and_a_float_one_overshoots() {
        use ColorRange::{InRange, Overshoot};
        use ColorSpace::Srgb;
        use NormalizedWidth::{F16, F32, U8, U16};
        let srgb = |width, range| color(Srgb, width, range).unwrap();
        let joined = |encodings: &[Encoding]| Encoding::join(encodings.iter().copied()).unwrap();
        assert_eq!(
            joined(&[srgb(U8, InRange), srgb(F16, Overshoot)]),
            srgb(F16, Overshoot)
        );
        assert_eq!(
            joined(&[srgb(U16, InRange), srgb(U8, InRange)]),
            srgb(U16, InRange)
        );
        assert_eq!(
            joined(&[srgb(U16, InRange), srgb(F16, InRange)]),
            srgb(F16, Overshoot)
        );
        assert_eq!(joined(&[srgb(F16, InRange)]), srgb(F16, Overshoot));
        assert_eq!(
            joined(&[srgb(F32, InRange), srgb(F16, Overshoot)]),
            srgb(F32, Overshoot),
            "the widest float, overshooting"
        );
        assert_eq!(joined(&[srgb(U8, InRange)]), srgb(U8, InRange));
    }

    /// Inputs disagreeing on space or alpha do not join; only `Color`s join,
    /// and at least one.
    #[test]
    fn a_join_refuses_disagreeing_spaces_and_other_kinds() {
        let linear_premultiplied = Encoding::color(
            ColorSpace::LinearSrgb,
            AlphaEncoding::Premultiplied,
            ColorStorage::U16,
        )
        .unwrap();
        assert!(Encoding::join([linear_premultiplied, Encoding::SRGB_U8_STRAIGHT]).is_err());
        assert!(Encoding::join([Encoding::SRGB_U8_STRAIGHT, radiance_f16()]).is_err());
        assert!(Encoding::join([]).is_err());
    }

    /// A linear `Color` in 8 bits would band: it is refused.
    #[test]
    fn a_colour_encoding_refuses_what_cannot_hold_it() {
        use ColorRange::Overshoot;
        use ColorSpace::{LinearSrgb, Srgb};
        use NormalizedWidth::{U8, U16};
        assert!(color(LinearSrgb, U8, Overshoot).is_err());
        assert!(color(LinearSrgb, U16, Overshoot).is_ok());
        assert!(color(Srgb, U8, Overshoot).is_ok());
    }

    /// A unorm width holds [0, 1] whatever range is asked; a float one holds
    /// the range asked; `Radiance` is never in range.
    #[test]
    fn a_colour_is_in_range_as_its_storage_says_and_radiance_never_is() {
        use ColorSpace::Srgb;
        let u8_asked_to_overshoot =
            color(Srgb, NormalizedWidth::U8, ColorRange::Overshoot).unwrap();
        assert!(u8_asked_to_overshoot.is_in_range());
        let float = |range| color(Srgb, NormalizedWidth::F16, range).unwrap();
        assert!(float(ColorRange::InRange).is_in_range());
        assert!(!float(ColorRange::Overshoot).is_in_range());
        assert!(!radiance_f16().is_in_range());
    }

    /// A `Color` in range is its overshooting twin bit for bit, and in
    /// linear light it is `Radiance`; the other way round needs a clamp, and
    /// an sRGB one decoding.
    #[test]
    fn a_colour_in_range_holds_as_its_wider_twins() {
        use ColorSpace::{LinearSrgb, Srgb};
        let linear = |range| color(LinearSrgb, NormalizedWidth::F16, range);
        let (in_range, overshoot) = (
            linear(ColorRange::InRange).unwrap(),
            linear(ColorRange::Overshoot).unwrap(),
        );
        let light = radiance_f16();
        assert!(in_range.holds_as(&overshoot));
        assert!(in_range.holds_as(&light));
        assert!(overshoot.holds_as(&light));
        assert!(!overshoot.holds_as(&in_range));
        assert!(!light.holds_as(&overshoot));
        let srgb = color(Srgb, NormalizedWidth::F16, ColorRange::Overshoot);
        assert!(!srgb.unwrap().holds_as(&light));
        assert!(overshoot.differs_only_in_storage(&light));
        assert!(!overshoot.differs_only_in_storage(&in_range), "a clamp");
        let nits = Encoding::Radiance {
            width: FloatWidth::F16,
            unit: RadianceUnit::Nits,
            alpha: AlphaEncoding::Straight,
        };
        assert!(!light.differs_only_in_storage(&nits), "a scale");
    }
}
