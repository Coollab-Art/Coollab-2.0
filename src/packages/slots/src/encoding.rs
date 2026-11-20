use crate::{ClockRole, InheritedRole, Role, TypeKind};
use serde::{Deserialize, Serialize};
use utils::{FloatBits, Result, internal_error, user_error};

/// How a value of one kind is stored: its width and that kind's own
/// parameters (a unit, a colour space). One variant per kind, so an encoding
/// that cannot hold its kind's values - an `Integer` in a float, light in 8
/// bits - cannot be written. An encoding may hold only part of its kind's
/// values where the compiler narrows into it by a policy of its own: a
/// display colour in [0, 1] (`ColorRange`), as an integer narrows to 32 bits
/// (`Narrowing`). A Bundle has none: its layout is an encoding of its own.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Encoding {
    Number(FloatWidth),
    Integer(IntWidth),
    Normalized(NormalizedWidth),
    SignedNormalized(SignedNormalizedWidth),
    Bool(BoolWidth),
    Text,
    RichText,
    Path,
    Enum,
    Event(BoolWidth),
    Color {
        storage: ColorStorage,
        space: ColorSpace,
        alpha: AlphaEncoding,
    },
    /// Always linear, in Rec. 709 primaries: a transfer function means
    /// nothing for light.
    Radiance {
        width: FloatWidth,
        unit: RadianceUnit,
        alpha: AlphaEncoding,
    },
    Angle {
        width: FloatWidth,
        unit: AngleUnit,
    },
    Phase(FloatWidth),
    Length {
        width: FloatWidth,
        unit: LengthUnit,
    },
    Position2D {
        width: FloatWidth,
        unit: LengthUnit,
    },
    Position3D {
        width: FloatWidth,
        unit: LengthUnit,
        space: CoordinateSpace,
    },
    Displacement2D {
        width: FloatWidth,
        unit: LengthUnit,
    },
    Direction2D(FloatWidth),
    Direction3D {
        storage: DirectionStorage,
        space: CoordinateSpace,
    },
    Rotation2D {
        width: FloatWidth,
        unit: AngleUnit,
    },
    /// In hertz.
    Frequency(FloatWidth),
    Size2D {
        width: FloatWidth,
        unit: LengthUnit,
    },
    ImageSize(IntWidth),
    TimePoint(TimeEncoding),
    Duration(TimeEncoding),
    Date,
    Depth(DepthWidth),
    RelativeDepth(FloatWidth),
    ImageEncoding,
    Vector2(FloatWidth),
    Vector3(FloatWidth),
    Vector4(FloatWidth),
    IntVector2(IntWidth),
    IntVector3(IntWidth),
    IntVector4(IntWidth),
    Matrix3(FloatWidth),
    Matrix4(FloatWidth),
}

/// How a display colour is stored: a unorm width holds [0, 1], a float one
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

/// Which display colours a float encoding holds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ColorRange {
    /// [0, 1] only, as its producer promises (a tonemapped render, a 16-bit
    /// PNG decoded to floats): what a unorm width would hold, in a float.
    InRange,
    /// Past 1 too (additive accumulation, a feedback buffer). Read where
    /// only [0, 1] is, it is clamped by the compiler.
    Overshoot,
}

/// What light is measured in. See `271-Color and Radiance.md`.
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
/// light between `RadianceUnit`s.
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

/// The widths of a float with no range of its own.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum FloatWidth {
    F16,
    F32,
    F64,
}

/// The widths of a value in [0, 1]: the unorm ones hold exactly that range.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum NormalizedWidth {
    U8,
    U16,
    F16,
    F32,
    F64,
}

/// The widths of a value in [-1, 1]: the snorm ones hold exactly that range.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum SignedNormalizedWidth {
    I8,
    I16,
    F16,
    F32,
    F64,
}

/// The unsigned widths hold only a slot whose domain is at or above 0: being
/// unsigned is a domain, not a type (`162-Value Widths and Shader Types.md`).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum IntWidth {
    I32,
    I64,
    U32,
}

impl IntWidth {
    pub fn is_unsigned(self) -> bool {
        match self {
            IntWidth::U32 => true,
            IntWidth::I32 | IntWidth::I64 => false,
        }
    }
}

/// How a truth value is stored: as itself, or as a `u32` where a uniform
/// block forbids `bool`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum BoolWidth {
    Native,
    U32,
}

/// The depth formats a GPU stores.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum DepthWidth {
    U16,
    F32,
}

/// How a time or a duration is stored.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum TimeEncoding {
    NanosecondsI64,
    /// An `f32` of seconds only resolves about 8 ms after a day.
    Seconds(FloatWidth),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ColorSpace {
    Srgb,
    LinearSrgb,
}

impl ColorSpace {
    /// A channel of this space in linear light, as `texel_conversion.wgsl`
    /// decodes it.
    pub fn channel_to_linear(self, channel: f32) -> f32 {
        match self {
            ColorSpace::Srgb if channel <= 0.04045 => channel / 12.92,
            ColorSpace::Srgb => ((channel + 0.055) / 1.055).powf(2.4),
            ColorSpace::LinearSrgb => channel,
        }
    }

    /// A channel in linear light encoded in this space, as
    /// `texel_conversion.wgsl` encodes it.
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

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum AngleUnit {
    Radians,
    Degrees,
    Turns,
}

// TODO(Slots) the length units the DataNodes need (a fraction of the render size's height, as shaders measure?) are settled when the DataNodes' pins carry slot contracts.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum LengthUnit {
    Pixels,
    Meters,
}

/// How a direction's components, each in [-1, 1], are stored.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum DirectionStorage {
    /// As they are, in a float.
    Float(FloatWidth),
    /// Mapped into [0, 1], `v * 0.5 + 0.5`, so a unorm width holds them: an
    /// 8-bit normal map.
    Mapped(NormalizedWidth),
}

/// The frame a position or a direction is expressed in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum CoordinateSpace {
    /// The scene's: a G-buffer's normals and positions.
    World,
    /// A surface's, its z along the surface normal: a material's normal map.
    Tangent,
}

/// What the compiler does where it narrows a value's integer width: the user
/// never picks it, since encodings are invisible to them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Narrowing {
    /// A counter keeps working: it wraps into the non-negative range, so
    /// `frame_index % n` goes on (a negative `%` is undefined in GLSL).
    Wrap,
    /// The high half mixed into the low one, so distinct seeds stay distinct.
    Fold,
    /// The nearest representable value.
    Clamp,
}

impl Encoding {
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

    /// A colour of `kind` - a `Color` or `Radiance` - stored as given.
    /// Refuses what cannot hold it faithfully: a linear colour in 8 bits
    /// bands its dark tones, light fits no unorm width and has no transfer
    /// function. Light is measured relative to the reference white, whatever
    /// range its float width says.
    pub fn color(
        kind: &TypeKind,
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
        match kind {
            TypeKind::Color => Ok(Encoding::Color {
                storage,
                space,
                alpha,
            }),
            TypeKind::Radiance => {
                let ColorStorage::Float { width, .. } = storage else {
                    return Err(user_error!("light fits no unorm width ({storage:?})")
                        .fix("store it as a float"));
                };
                if space != ColorSpace::LinearSrgb {
                    return Err(user_error!("light is linear, never in {space:?}")
                        .fix("store it in linear light"));
                }
                Ok(Encoding::Radiance {
                    width,
                    unit: RadianceUnit::Relative,
                    alpha,
                })
            }
            kind => Err(internal_error!("a {kind:?} is not a colour")),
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

    /// Its colour space, for a colour: light's is linear.
    pub fn color_space(&self) -> Option<ColorSpace> {
        match self {
            Encoding::Color { space, .. } => Some(*space),
            Encoding::Radiance { .. } => Some(ColorSpace::LinearSrgb),
            _ => None,
        }
    }

    /// What its light is measured in, for a colour: a display colour's 1 is
    /// the reference white, as it is read as light (`Color < Radiance`).
    pub fn radiance_unit(&self) -> Option<RadianceUnit> {
        match self {
            Encoding::Color { .. } => Some(RadianceUnit::Relative),
            Encoding::Radiance { unit, .. } => Some(*unit),
            _ => None,
        }
    }

    /// Whether it holds display colours in [0, 1] only: a unorm width, or a
    /// float one its producer promises in range. Never light.
    pub fn is_in_range(&self) -> bool {
        match self {
            Encoding::Color { storage, .. } => storage.is_in_range(),
            _ => false,
        }
    }

    /// Whether data in this encoding, converted into `to`, is clamped into
    /// [0, 1]: an overshoot - a display colour past 1, or light - read where
    /// only [0, 1] is held.
    pub fn is_clamped_into(&self, to: &Encoding) -> bool {
        self.kind().is_color() && !self.is_in_range() && to.is_in_range()
    }

    /// The same display colour encoding, holding [0, 1] only: what a reading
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
    /// same encoding, a display colour in range in the overshooting twin of
    /// its float encoding, or one in linear light as light of the same float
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

    /// Whether `other` holds the same values in the same way but for its
    /// storage - its width and, for a direction, whether it is mapped: a copy
    /// between them only rewrites each texel's number format.
    pub fn differs_only_in_storage(&self, other: &Encoding) -> bool {
        let (kind, other_kind) = (self.kind(), other.kind());
        // A display colour in linear light and light relative to the
        // reference white hold the same numbers.
        if kind != other_kind && !(kind.is_color() && other_kind.is_color()) {
            return false;
        }
        match *self {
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
            | Encoding::Phase(_)
            | Encoding::Direction2D(_)
            | Encoding::Frequency(_)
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
            | Encoding::Matrix4(_) => true,
            // A clamp into [0, 1] is no copy.
            Encoding::Color { .. } | Encoding::Radiance { .. } => {
                self.has_same_space_and_alpha(other)
                    && self.radiance_unit() == other.radiance_unit()
                    && !self.is_clamped_into(other)
            }
            Encoding::Angle { unit, .. } => {
                matches!(other, Encoding::Angle { unit: other, .. } if *other == unit)
            }
            Encoding::Rotation2D { unit, .. } => {
                matches!(other, Encoding::Rotation2D { unit: other, .. } if *other == unit)
            }
            Encoding::Length { unit, .. } => {
                matches!(other, Encoding::Length { unit: other, .. } if *other == unit)
            }
            Encoding::Position2D { unit, .. } => {
                matches!(other, Encoding::Position2D { unit: other, .. } if *other == unit)
            }
            Encoding::Displacement2D { unit, .. } => {
                matches!(other, Encoding::Displacement2D { unit: other, .. } if *other == unit)
            }
            Encoding::Size2D { unit, .. } => {
                matches!(other, Encoding::Size2D { unit: other, .. } if *other == unit)
            }
            Encoding::Position3D { unit, space, .. } => matches!(
                other,
                Encoding::Position3D { unit: other_unit, space: other_space, .. }
                    if *other_unit == unit && *other_space == space
            ),
            Encoding::Direction3D { space, .. } => matches!(
                other,
                Encoding::Direction3D { space: other_space, .. } if *other_space == space
            ),
        }
    }

    /// The width of its integer components, for an encoding of integers.
    pub fn int_width(&self) -> Option<IntWidth> {
        match self {
            Encoding::Integer(width)
            | Encoding::ImageSize(width)
            | Encoding::IntVector2(width)
            | Encoding::IntVector3(width)
            | Encoding::IntVector4(width) => Some(*width),
            Encoding::Number(_)
            | Encoding::Normalized(_)
            | Encoding::SignedNormalized(_)
            | Encoding::Bool(_)
            | Encoding::Text
            | Encoding::RichText
            | Encoding::Path
            | Encoding::Enum
            | Encoding::Event(_)
            | Encoding::Color { .. }
            | Encoding::Radiance { .. }
            | Encoding::Angle { .. }
            | Encoding::Phase(_)
            | Encoding::Length { .. }
            | Encoding::Position2D { .. }
            | Encoding::Position3D { .. }
            | Encoding::Displacement2D { .. }
            | Encoding::Direction2D(_)
            | Encoding::Direction3D { .. }
            | Encoding::Rotation2D { .. }
            | Encoding::Frequency(_)
            | Encoding::Size2D { .. }
            | Encoding::TimePoint(_)
            | Encoding::Duration(_)
            | Encoding::Date
            | Encoding::Depth(_)
            | Encoding::RelativeDepth(_)
            | Encoding::ImageEncoding
            | Encoding::Vector2(_)
            | Encoding::Vector3(_)
            | Encoding::Vector4(_)
            | Encoding::Matrix3(_)
            | Encoding::Matrix4(_) => None,
        }
    }

    /// How a colour is stored: light's overshoots.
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
            | Encoding::Phase(_)
            | Encoding::Length { .. }
            | Encoding::Position2D { .. }
            | Encoding::Position3D { .. }
            | Encoding::Displacement2D { .. }
            | Encoding::Direction2D(_)
            | Encoding::Direction3D { .. }
            | Encoding::Rotation2D { .. }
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

    /// Whether it stores integers without a sign, which only a slot whose
    /// domain is at or above 0 may declare.
    pub fn is_unsigned(&self) -> bool {
        self.int_width().is_some_and(IntWidth::is_unsigned)
    }

    /// Whether this encoding stores values of `kind`.
    pub fn stores(&self, kind: &TypeKind) -> bool {
        self.kind() == *kind
    }

    /// The kind this encoding stores.
    pub fn kind(&self) -> TypeKind {
        match self {
            Encoding::Number(_) => TypeKind::Number,
            Encoding::Integer(_) => TypeKind::Integer,
            Encoding::Normalized(_) => TypeKind::Normalized,
            Encoding::SignedNormalized(_) => TypeKind::SignedNormalized,
            Encoding::Bool(_) => TypeKind::Bool,
            Encoding::Text => TypeKind::Text,
            Encoding::RichText => TypeKind::RichText,
            Encoding::Path => TypeKind::Path,
            Encoding::Enum => TypeKind::Enum,
            Encoding::Event(_) => TypeKind::Event,
            Encoding::Color { .. } => TypeKind::Color,
            Encoding::Radiance { .. } => TypeKind::Radiance,
            Encoding::Angle { .. } => TypeKind::Angle,
            Encoding::Phase(_) => TypeKind::Phase,
            Encoding::Length { .. } => TypeKind::Length,
            Encoding::Position2D { .. } => TypeKind::Position2D,
            Encoding::Position3D { .. } => TypeKind::Position3D,
            Encoding::Displacement2D { .. } => TypeKind::Displacement2D,
            Encoding::Direction2D(_) => TypeKind::Direction2D,
            Encoding::Direction3D { .. } => TypeKind::Direction3D,
            Encoding::Rotation2D { .. } => TypeKind::Rotation2D,
            Encoding::Frequency(_) => TypeKind::Frequency,
            Encoding::Size2D { .. } => TypeKind::Size2D,
            Encoding::ImageSize(_) => TypeKind::ImageSize,
            Encoding::TimePoint(_) => TypeKind::TimePoint,
            Encoding::Duration(_) => TypeKind::Duration,
            Encoding::Date => TypeKind::Date,
            Encoding::Depth(_) => TypeKind::Depth,
            Encoding::RelativeDepth(_) => TypeKind::RelativeDepth,
            Encoding::ImageEncoding => TypeKind::ImageEncoding,
            Encoding::Vector2(_) => TypeKind::Vector2,
            Encoding::Vector3(_) => TypeKind::Vector3,
            Encoding::Vector4(_) => TypeKind::Vector4,
            Encoding::IntVector2(_) => TypeKind::IntVector2,
            Encoding::IntVector3(_) => TypeKind::IntVector3,
            Encoding::IntVector4(_) => TypeKind::IntVector4,
            Encoding::Matrix3(_) => TypeKind::Matrix3,
            Encoding::Matrix4(_) => TypeKind::Matrix4,
        }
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

impl FloatWidth {
    /// The same width, as a value in [0, 1] would be stored.
    pub fn as_normalized(self) -> NormalizedWidth {
        match self {
            FloatWidth::F16 => NormalizedWidth::F16,
            FloatWidth::F32 => NormalizedWidth::F32,
            FloatWidth::F64 => NormalizedWidth::F64,
        }
    }
}

impl Narrowing {
    /// How narrowing an integer to 32 bits treats a value that doesn't fit,
    /// decided by the role its slot plays.
    pub fn for_role(role: Option<&Role>) -> Narrowing {
        match role {
            Some(Role::Inherited(InheritedRole::Clock(ClockRole::FrameIndex))) => Narrowing::Wrap,
            Some(Role::Seed) => Narrowing::Fold,
            _ => Narrowing::Clamp,
        }
    }

    pub fn to_i32(self, value: i64) -> i32 {
        match self {
            #[expect(clippy::cast_possible_truncation, reason = "wrapped into range first")]
            Narrowing::Wrap => value.rem_euclid(1 << 31) as i32,
            #[expect(
                clippy::cast_possible_truncation,
                reason = "the high half is mixed in first"
            )]
            Narrowing::Fold => (value ^ (value >> 32)) as i32,
            #[expect(clippy::cast_possible_truncation, reason = "clamped into range first")]
            Narrowing::Clamp => value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
        }
    }

    pub fn to_u32(self, value: i64) -> u32 {
        match self {
            #[expect(clippy::cast_possible_truncation, reason = "wrapped into range first")]
            Narrowing::Wrap => value.rem_euclid(1 << 32) as u32,
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the high half is mixed in first"
            )]
            Narrowing::Fold => (value ^ (value >> 32)) as u32,
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "clamped into range first"
            )]
            Narrowing::Clamp => value.clamp(0, i64::from(u32::MAX)) as u32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_encoding_stores_its_own_kind_only() {
        assert!(Encoding::Number(FloatWidth::F32).stores(&TypeKind::Number));
        assert!(!Encoding::Number(FloatWidth::F32).stores(&TypeKind::Integer));
        assert!(Encoding::Enum.stores(&TypeKind::Enum));
        let light = Encoding::Radiance {
            width: FloatWidth::F16,
            unit: RadianceUnit::Relative,
            alpha: AlphaEncoding::Straight,
        };
        assert!(!light.stores(&TypeKind::Color));
    }

    /// A direction mapped into 8 bits and one stored as floats in the same
    /// space differ only in how each texel is stored; one in another space
    /// holds other values.
    #[test]
    fn only_storage_differs_between_two_directions_of_one_space() {
        let direction = |storage, space| Encoding::Direction3D { storage, space };
        let mapped = direction(
            DirectionStorage::Mapped(NormalizedWidth::U8),
            CoordinateSpace::Tangent,
        );
        assert!(mapped.differs_only_in_storage(&direction(
            DirectionStorage::Float(FloatWidth::F16),
            CoordinateSpace::Tangent
        )));
        assert!(!mapped.differs_only_in_storage(&direction(
            DirectionStorage::Mapped(NormalizedWidth::U8),
            CoordinateSpace::World
        )));
        assert!(!mapped.differs_only_in_storage(&Encoding::Vector3(FloatWidth::F16)));
    }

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

    fn color(
        kind: TypeKind,
        space: ColorSpace,
        width: NormalizedWidth,
        range: ColorRange,
    ) -> Result<Encoding> {
        Encoding::color(
            &kind,
            space,
            AlphaEncoding::Straight,
            ColorStorage::new(width, range),
        )
    }

    /// What would band, clip or mean nothing is refused: a linear colour
    /// in 8 bits, light in a unorm width or through a transfer function.
    #[test]
    fn a_colour_encoding_refuses_what_cannot_hold_it() {
        use ColorRange::Overshoot;
        use ColorSpace::{LinearSrgb, Srgb};
        use NormalizedWidth::{F16, F32, U8, U16};
        assert!(color(TypeKind::Color, LinearSrgb, U8, Overshoot).is_err());
        assert!(color(TypeKind::Color, LinearSrgb, U16, Overshoot).is_ok());
        assert!(color(TypeKind::Radiance, LinearSrgb, U16, Overshoot).is_err());
        assert!(color(TypeKind::Radiance, Srgb, F16, Overshoot).is_err());
        assert!(color(TypeKind::Radiance, LinearSrgb, F16, Overshoot).is_ok());
        assert!(color(TypeKind::Number, Srgb, F32, Overshoot).is_err());
    }

    /// A unorm width holds [0, 1] whatever range is asked; a float one holds
    /// the range asked; light is never in range.
    #[test]
    fn a_colour_is_in_range_as_its_storage_says_and_light_never_is() {
        use ColorSpace::{LinearSrgb, Srgb};
        let u8_asked_to_overshoot = color(
            TypeKind::Color,
            Srgb,
            NormalizedWidth::U8,
            ColorRange::Overshoot,
        )
        .unwrap();
        assert!(u8_asked_to_overshoot.is_in_range());
        let float = |range| color(TypeKind::Color, Srgb, NormalizedWidth::F16, range).unwrap();
        assert!(float(ColorRange::InRange).is_in_range());
        assert!(!float(ColorRange::Overshoot).is_in_range());
        let light = color(
            TypeKind::Radiance,
            LinearSrgb,
            NormalizedWidth::F16,
            ColorRange::InRange,
        )
        .unwrap();
        assert!(!light.is_in_range());
        assert_eq!(light.radiance_unit(), Some(RadianceUnit::Relative));
    }

    /// A display colour in range is its overshooting twin bit for bit, and
    /// in linear light it is light; the other way round needs a clamp, and
    /// an sRGB one decoding.
    #[test]
    fn a_colour_in_range_holds_as_its_wider_twins() {
        use ColorSpace::{LinearSrgb, Srgb};
        let linear = |range| color(TypeKind::Color, LinearSrgb, NormalizedWidth::F16, range);
        let (in_range, overshoot) = (
            linear(ColorRange::InRange).unwrap(),
            linear(ColorRange::Overshoot).unwrap(),
        );
        let light = color(
            TypeKind::Radiance,
            LinearSrgb,
            NormalizedWidth::F16,
            ColorRange::Overshoot,
        )
        .unwrap();
        assert!(in_range.holds_as(&overshoot));
        assert!(in_range.holds_as(&light));
        assert!(overshoot.holds_as(&light));
        assert!(!overshoot.holds_as(&in_range));
        assert!(!light.holds_as(&overshoot));
        let srgb = color(
            TypeKind::Color,
            Srgb,
            NormalizedWidth::F16,
            ColorRange::Overshoot,
        );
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

    /// A counter wraps, a seed folds, the rest clamps.
    #[test]
    fn narrowing_depends_on_the_role() {
        assert_eq!(
            Narrowing::for_role(Some(&Role::Inherited(InheritedRole::Clock(
                ClockRole::FrameIndex
            )))),
            Narrowing::Wrap
        );
        assert_eq!(Narrowing::for_role(Some(&Role::Seed)), Narrowing::Fold);
    }

    /// A frame index wraps, so `% n` goes on; distinct seeds differing only
    /// in their high half stay distinct; anything else clamps.
    #[test]
    fn narrowing_keeps_what_each_role_needs() {
        let past_i32 = i64::from(i32::MAX) + 3;
        assert_eq!(Narrowing::Wrap.to_i32(past_i32), 2);
        assert_eq!(Narrowing::Clamp.to_i32(past_i32), i32::MAX);
        assert_eq!(Narrowing::Clamp.to_i32(-past_i32), i32::MIN);
        assert_eq!(Narrowing::Clamp.to_u32(-1), 0);
        assert_ne!(
            Narrowing::Fold.to_i32(1),
            Narrowing::Fold.to_i32(1 + (1 << 32))
        );
        assert_eq!(Narrowing::Fold.to_i32(12), 12);
        assert_eq!(
            Narrowing::for_role(Some(&Role::Intensity)),
            Narrowing::Clamp
        );
        assert_eq!(Narrowing::for_role(None), Narrowing::Clamp);
    }
}
