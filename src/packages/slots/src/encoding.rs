use crate::{ClockRole, InheritedRole, Role, TypeKind};
use serde::{Deserialize, Serialize};
use utils::{Result, internal_error, user_error};

/// How a value of one kind is stored: its width and that kind's own
/// parameters (a unit, a colour space). One variant per kind, so an encoding
/// that cannot hold its kind's values - an `Integer` in a float, a `Color`
/// in 8 bits - cannot be written. A Bundle has none: its layout is an
/// encoding of its own.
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
    SdrColor {
        width: NormalizedWidth,
        space: ColorSpace,
        alpha: AlphaEncoding,
    },
    Color {
        width: FloatWidth,
        space: ColorSpace,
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
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Backdrop {
    pub red: f32,
    pub green: f32,
    pub blue: f32,
}

impl Backdrop {
    pub const BLACK: Backdrop = Backdrop {
        red: 0.,
        green: 0.,
        blue: 0.,
    };

    pub fn in_linear_light(self) -> [f32; 3] {
        self.channels()
            .map(|channel| ColorSpace::Srgb.channel_to_linear(channel))
    }

    fn channels(self) -> [f32; 3] {
        [self.red, self.green, self.blue]
    }
}

impl PartialEq for Backdrop {
    fn eq(&self, other: &Self) -> bool {
        self.channels().map(f32::to_bits) == other.channels().map(f32::to_bits)
    }
}

impl Eq for Backdrop {}

impl std::hash::Hash for Backdrop {
    fn hash<H: std::hash::Hasher>(&self, hasher: &mut H) {
        self.channels().map(f32::to_bits).hash(hasher);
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

    pub fn composites(self) -> bool {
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
    pub const SRGB_U8_PREMULTIPLIED: Encoding = Encoding::SdrColor {
        width: NormalizedWidth::U8,
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Premultiplied,
    };
    /// An 8-bit sRGB colour with straight alpha: what a PNG holds, and what a
    /// shader reading raw texture bytes sees.
    pub const SRGB_U8_STRAIGHT: Encoding = Encoding::SdrColor {
        width: NormalizedWidth::U8,
        space: ColorSpace::Srgb,
        alpha: AlphaEncoding::Straight,
    };

    /// A colour of `kind` - an `SdrColor` or a `Color` - stored as given.
    /// Refuses what cannot hold it faithfully: a linear colour in 8 bits
    /// bands its dark tones, and a colour of any range fits no unorm width.
    pub fn color(
        kind: &TypeKind,
        space: ColorSpace,
        alpha: AlphaEncoding,
        width: NormalizedWidth,
    ) -> Result<Encoding> {
        if space == ColorSpace::LinearSrgb && width == NormalizedWidth::U8 {
            return Err(
                user_error!("a linear colour in 8 bits bands its dark tones")
                    .fix("store it in 16 bits, or as sRGB"),
            );
        }
        match kind {
            TypeKind::SdrColor => Ok(Encoding::SdrColor {
                width,
                space,
                alpha,
            }),
            TypeKind::Color => {
                let width = match width {
                    NormalizedWidth::F16 => FloatWidth::F16,
                    NormalizedWidth::F32 => FloatWidth::F32,
                    NormalizedWidth::F64 => FloatWidth::F64,
                    NormalizedWidth::U8 | NormalizedWidth::U16 => {
                        return Err(user_error!(
                            "a colour of any range fits no unorm width ({width:?})"
                        )
                        .fix("store it as a float"));
                    }
                };
                Ok(Encoding::Color {
                    width,
                    space,
                    alpha,
                })
            }
            kind => Err(internal_error!("a {kind:?} is not a colour")),
        }
    }

    /// How its alpha is stored, for a colour.
    pub fn alpha(&self) -> Option<AlphaEncoding> {
        match self {
            Encoding::SdrColor { alpha, .. } | Encoding::Color { alpha, .. } => Some(*alpha),
            _ => None,
        }
    }

    /// Whether it stores an alpha: a colour's straight or premultiplied one.
    pub fn has_alpha(&self) -> bool {
        self.alpha().is_some_and(AlphaEncoding::has_alpha)
    }

    /// Its colour space, for a colour.
    pub fn color_space(&self) -> Option<ColorSpace> {
        match self {
            Encoding::SdrColor { space, .. } | Encoding::Color { space, .. } => Some(*space),
            _ => None,
        }
    }

    /// Whether data in this encoding is data in `other`, bit for bit: the
    /// same encoding, or an SDR colour in the float width, space and alpha of
    /// an `other` of any range (`SdrColor < Color`).
    pub fn holds_as(&self, other: &Encoding) -> bool {
        if self == other {
            return true;
        }
        match (self, other) {
            (
                Encoding::SdrColor {
                    width,
                    space,
                    alpha,
                },
                Encoding::Color { .. },
            ) => Encoding::color(&TypeKind::Color, *space, *alpha, *width)
                .is_ok_and(|read| read == *other),
            _ => false,
        }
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
        // An SDR colour and a colour of any range differ only in range.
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
            Encoding::SdrColor { .. } | Encoding::Color { .. } => {
                self.has_same_space_and_alpha(other)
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
            | Encoding::SdrColor { .. }
            | Encoding::Color { .. }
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

    /// A colour's width, whatever its range.
    pub fn color_width(&self) -> Option<NormalizedWidth> {
        match self {
            Encoding::SdrColor { width, .. } => Some(*width),
            Encoding::Color { width, .. } => Some(match width {
                FloatWidth::F16 => NormalizedWidth::F16,
                FloatWidth::F32 => NormalizedWidth::F32,
                FloatWidth::F64 => NormalizedWidth::F64,
            }),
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
            Encoding::SdrColor { .. } => TypeKind::SdrColor,
            Encoding::Color { .. } => TypeKind::Color,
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
        let color = Encoding::Color {
            width: FloatWidth::F16,
            space: ColorSpace::LinearSrgb,
            alpha: AlphaEncoding::Straight,
        };
        assert!(!color.stores(&TypeKind::SdrColor));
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
        let white = AlphaRemoval::CompositeOver(Backdrop {
            red: 1.,
            green: 1.,
            blue: 1.,
        });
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

    /// What would band, or clip, is refused.
    #[test]
    fn a_colour_encoding_refuses_what_cannot_hold_it() {
        let straight = AlphaEncoding::Straight;
        assert!(
            Encoding::color(
                &TypeKind::SdrColor,
                ColorSpace::LinearSrgb,
                straight,
                NormalizedWidth::U8
            )
            .is_err()
        );
        assert!(
            Encoding::color(
                &TypeKind::SdrColor,
                ColorSpace::LinearSrgb,
                straight,
                NormalizedWidth::U16
            )
            .is_ok()
        );
        assert!(
            Encoding::color(
                &TypeKind::Color,
                ColorSpace::Srgb,
                straight,
                NormalizedWidth::U8
            )
            .is_err()
        );
        assert!(
            Encoding::color(
                &TypeKind::Color,
                ColorSpace::LinearSrgb,
                straight,
                NormalizedWidth::F16
            )
            .is_ok()
        );
        assert!(
            Encoding::color(
                &TypeKind::Number,
                ColorSpace::Srgb,
                straight,
                NormalizedWidth::F32
            )
            .is_err()
        );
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
