use crate::ValueType;
use serde::{Deserialize, Serialize};

mod color;
mod narrowing;

pub use color::*;
pub use narrowing::*;

/// How a value of one ValueType is stored: its width and that ValueType's own
/// parameters (a unit, a colour space). One variant per ValueType, so an encoding
/// that cannot hold its ValueType's values - an `Integer` in a float, `Radiance` in 8
/// bits - cannot be written. An encoding may hold only part of its ValueType's
/// values where the compiler narrows into it by a policy of its own: a
/// `Color` in [0, 1] (`ColorRange`), as an integer narrows to 32 bits
/// (`Narrowing`). A Bundle has none: its layout is an encoding of its own.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Encoding {
    Number(FloatWidth),
    Integer(IntWidth),
    Percentage(ChannelWidth),
    SignedPercentage(SignedPercentageWidth),
    Opacity(ChannelWidth),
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
    /// nothing for `Radiance`.
    Radiance {
        width: FloatWidth,
        unit: RadianceUnit,
        alpha: AlphaEncoding,
    },
    Angle {
        width: FloatWidth,
        unit: AngleUnit,
    },
    Length {
        width: FloatWidth,
        unit: LengthUnit,
    },
    // TODO(Slots) in its position's unit, once the length units are designed (`LengthUnit`).
    SignedDistance(FloatWidth),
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
    Displacement3D {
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
    /// A unit quaternion, `x, y, z, w`: a `vec4f` in a shader.
    Rotation3D(FloatWidth),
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

/// The widths of a float with no range of its own, narrowest first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
pub enum FloatWidth {
    F16,
    F32,
    F64,
}

/// The widths of a channel in [0, 1] - a `Percentage`, an `Opacity`, a colour's channel: the unorm
/// ones hold only [0, 1], a float one also what leaves it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ChannelWidth {
    // TODO(Slots) A `Percentage` is unbounded, so one past 1 (120%) stored in a unorm width is
    // clamped to 1 by the texture write without anyone knowing: warn where a value is narrowed
    // into one, or pick a float width when the values leave [0, 1].
    U8,
    U16,
    F16,
    F32,
    F64,
}

/// The widths of a `SignedPercentage`: the snorm ones hold only [-1, 1], a float one also what
/// leaves it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum SignedPercentageWidth {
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

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, strum::EnumIter)]
pub enum AngleUnit {
    Radians,
    Degrees,
    Turns,
}

impl AngleUnit {
    /// `angle`, in this unit, in `to`.
    pub fn converted(self, angle: f64, to: AngleUnit) -> f64 {
        // As it is in its own unit, which the factor would round.
        if self == to {
            return angle;
        }
        angle * to.per_turn() / self.per_turn()
    }

    fn per_turn(self) -> f64 {
        match self {
            AngleUnit::Radians => std::f64::consts::TAU,
            AngleUnit::Degrees => 360.,
            AngleUnit::Turns => 1.,
        }
    }
}

// TODO(Slots) the length units the HirNodes need are settled by step 5b's unit design (`Length Unit.md`), which replaces `SceneUnits`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum LengthUnit {
    Pixels,
    Meters,
    /// Provisional: the one frame every 2D length and position is in until step 5b designs the
    /// units. The frame a ValueFunction of a `Position2D` is evaluated in where it is baked
    /// (`compiler::gpu_helpers::HirBake`), and the particle sprites are drawn in: `y` from -1 at
    /// the bottom of the image to 1 at its top, `x` as far as the aspect takes it. A length of 1
    /// is half the image's height, and a disk is round at any aspect.
    SceneUnits,
}

/// How a direction's components, each in [-1, 1], are stored.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum DirectionStorage {
    /// As they are, in a float.
    Float(FloatWidth),
    /// Mapped into [0, 1], `v * 0.5 + 0.5`, so a unorm width holds them: an
    /// 8-bit normal map.
    Mapped(ChannelWidth),
}

/// The frame a position or a direction is expressed in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum CoordinateSpace {
    /// The scene's: a G-buffer's normals and positions.
    World,
    /// A surface's, its z along the surface normal: a material's normal map.
    Tangent,
}

impl Encoding {
    /// Whether `other` holds the same values in the same way but for its
    /// storage - its width and, for a direction, whether it is mapped: a copy
    /// between them only rewrites each texel's number format.
    pub fn differs_only_in_storage(&self, other: &Encoding) -> bool {
        let (value_type, other_value_type) = (self.value_type(), other.value_type());
        // A `Color` in linear light and `Radiance` relative to the
        // reference white hold the same numbers.
        if value_type != other_value_type && !(value_type.is_color() && other_value_type.is_color())
        {
            return false;
        }
        match *self {
            Encoding::Number(_)
            | Encoding::Integer(_)
            | Encoding::Percentage(_)
            | Encoding::SignedPercentage(_)
            | Encoding::Opacity(_)
            | Encoding::Bool(_)
            | Encoding::Text
            | Encoding::RichText
            | Encoding::Path
            | Encoding::Enum
            | Encoding::Event(_)
            | Encoding::SignedDistance(_)
            | Encoding::Direction2D(_)
            | Encoding::Rotation3D(_)
            | Encoding::Frequency(_)
            | Encoding::ImageSize(_)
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
            // Nanoseconds and seconds are two units, not two widths.
            Encoding::TimePoint(time) | Encoding::Duration(time) => match other {
                Encoding::TimePoint(other) | Encoding::Duration(other) => matches!(
                    (time, other),
                    (TimeEncoding::NanosecondsI64, TimeEncoding::NanosecondsI64)
                        | (TimeEncoding::Seconds(_), TimeEncoding::Seconds(_))
                ),
                _ => false,
            },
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
            Encoding::Displacement3D { unit, .. } => {
                matches!(other, Encoding::Displacement3D { unit: other, .. } if *other == unit)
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
    /// Whether a plain number is a value of this encoding as it is, in its
    /// unit: an opacity, a duration in seconds, a 2D rotation in radians -
    /// what a CSV's column of numbers stands for.
    pub fn holds_plain_numbers(&self) -> bool {
        matches!(
            self,
            Encoding::Percentage(_)
                | Encoding::Opacity(_)
                | Encoding::Duration(TimeEncoding::Seconds(_))
                | Encoding::Rotation2D {
                    unit: AngleUnit::Radians,
                    ..
                }
        )
    }

    pub fn int_width(&self) -> Option<IntWidth> {
        match self {
            Encoding::Integer(width)
            | Encoding::ImageSize(width)
            | Encoding::IntVector2(width)
            | Encoding::IntVector3(width)
            | Encoding::IntVector4(width) => Some(*width),
            Encoding::Number(_)
            | Encoding::Percentage(_)
            | Encoding::SignedPercentage(_)
            | Encoding::Opacity(_)
            | Encoding::Bool(_)
            | Encoding::Text
            | Encoding::RichText
            | Encoding::Path
            | Encoding::Enum
            | Encoding::Event(_)
            | Encoding::Color { .. }
            | Encoding::Radiance { .. }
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

    /// Whether it stores integers without a sign, which only a slot whose
    /// domain is at or above 0 may declare.
    pub fn is_unsigned(&self) -> bool {
        self.int_width().is_some_and(IntWidth::is_unsigned)
    }

    /// Whether this encoding stores values of `value_type`, as `value_type` is held
    /// ([`ValueType::held_as`]: an `Index` in an integer one).
    pub fn stores(&self, value_type: &ValueType) -> bool {
        self.value_type() == value_type.held_as()
    }

    /// The ValueType this encoding stores.
    pub fn value_type(&self) -> ValueType {
        match self {
            Encoding::Number(_) => ValueType::Number,
            Encoding::Integer(_) => ValueType::Integer,
            Encoding::Percentage(_) => ValueType::Percentage,
            Encoding::SignedPercentage(_) => ValueType::SignedPercentage,
            Encoding::Opacity(_) => ValueType::Opacity,
            Encoding::Bool(_) => ValueType::Bool,
            Encoding::Text => ValueType::Text,
            Encoding::RichText => ValueType::RichText,
            Encoding::Path => ValueType::Path,
            Encoding::Enum => ValueType::Enum,
            Encoding::Event(_) => ValueType::Event,
            Encoding::Color { .. } => ValueType::Color,
            Encoding::Radiance { .. } => ValueType::Radiance,
            Encoding::Angle { .. } => ValueType::Angle,
            Encoding::Length { .. } => ValueType::Length,
            Encoding::SignedDistance(_) => ValueType::SignedDistance,
            Encoding::Position2D { .. } => ValueType::Position2D,
            Encoding::Position3D { .. } => ValueType::Position3D,
            Encoding::Displacement2D { .. } => ValueType::Displacement2D,
            Encoding::Displacement3D { .. } => ValueType::Displacement3D,
            Encoding::Direction2D(_) => ValueType::Direction2D,
            Encoding::Direction3D { .. } => ValueType::Direction3D,
            Encoding::Rotation2D { .. } => ValueType::Rotation2D,
            Encoding::Rotation3D(_) => ValueType::Rotation3D,
            Encoding::Frequency(_) => ValueType::Frequency,
            Encoding::Size2D { .. } => ValueType::Size2D,
            Encoding::ImageSize(_) => ValueType::ImageSize,
            Encoding::TimePoint(_) => ValueType::TimePoint,
            Encoding::Duration(_) => ValueType::Duration,
            Encoding::Date => ValueType::Date,
            Encoding::Depth(_) => ValueType::Depth,
            Encoding::RelativeDepth(_) => ValueType::RelativeDepth,
            Encoding::ImageEncoding => ValueType::ImageEncoding,
            Encoding::Vector2(_) => ValueType::Vector2,
            Encoding::Vector3(_) => ValueType::Vector3,
            Encoding::Vector4(_) => ValueType::Vector4,
            Encoding::IntVector2(_) => ValueType::IntVector2,
            Encoding::IntVector3(_) => ValueType::IntVector3,
            Encoding::IntVector4(_) => ValueType::IntVector4,
            Encoding::Matrix3(_) => ValueType::Matrix3,
            Encoding::Matrix4(_) => ValueType::Matrix4,
        }
    }
}

impl Encoding {
    /// The form a CPU `Value` of `value_type` holds its value in, 64-bit where it
    /// is a number: there is one per ValueType, a `Value` carrying no encoding at
    /// runtime. A 2D length or position is in `LengthUnit::SceneUnits`; `None` for a 3D position,
    /// whose unit is not designed yet, and for a depth, whose `f64` no `DepthWidth` names.
    pub fn of_cpu_value(value_type: ValueType) -> Option<Encoding> {
        use crate::prelude::{ColorValue, RadianceValue};
        Some(match value_type {
            ValueType::Number => Encoding::Number(FloatWidth::F64),
            ValueType::Integer | ValueType::Index => Encoding::Integer(IntWidth::I64),
            ValueType::Percentage => Encoding::Percentage(ChannelWidth::F64),
            ValueType::SignedPercentage => Encoding::SignedPercentage(SignedPercentageWidth::F64),
            ValueType::Opacity => Encoding::Opacity(ChannelWidth::F64),
            ValueType::Bool => Encoding::Bool(BoolWidth::Native),
            ValueType::Text => Encoding::Text,
            ValueType::RichText => Encoding::RichText,
            ValueType::Path => Encoding::Path,
            ValueType::Enum => Encoding::Enum,
            ValueType::Event => Encoding::Event(BoolWidth::Native),
            ValueType::Color => ColorValue::ENCODING,
            ValueType::Radiance => RadianceValue::ENCODING,
            ValueType::Angle => Encoding::Angle {
                width: FloatWidth::F64,
                unit: AngleUnit::Radians,
            },
            ValueType::Rotation2D => Encoding::Rotation2D {
                width: FloatWidth::F64,
                unit: AngleUnit::Radians,
            },
            ValueType::Rotation3D => Encoding::Rotation3D(FloatWidth::F64),
            ValueType::Length => Encoding::Length {
                width: FloatWidth::F64,
                unit: LengthUnit::SceneUnits,
            },
            ValueType::Position2D => Encoding::Position2D {
                width: FloatWidth::F64,
                unit: LengthUnit::SceneUnits,
            },
            ValueType::Displacement2D => Encoding::Displacement2D {
                width: FloatWidth::F64,
                unit: LengthUnit::SceneUnits,
            },
            ValueType::Displacement3D => Encoding::Displacement3D {
                width: FloatWidth::F64,
                unit: LengthUnit::SceneUnits,
            },
            ValueType::Size2D => Encoding::Size2D {
                width: FloatWidth::F64,
                unit: LengthUnit::SceneUnits,
            },
            ValueType::Position3D => Encoding::Position3D {
                width: FloatWidth::F64,
                unit: LengthUnit::SceneUnits,
                space: CoordinateSpace::World,
            },
            ValueType::SignedDistance => Encoding::SignedDistance(FloatWidth::F64),
            ValueType::Direction2D => Encoding::Direction2D(FloatWidth::F64),
            // A value set on an input is in the scene's frame.
            ValueType::Direction3D => Encoding::Direction3D {
                storage: DirectionStorage::Float(FloatWidth::F64),
                space: CoordinateSpace::World,
            },
            ValueType::Frequency => Encoding::Frequency(FloatWidth::F64),
            ValueType::ImageSize => Encoding::ImageSize(IntWidth::U32),
            ValueType::ImageEncoding => Encoding::ImageEncoding,
            ValueType::TimePoint => Encoding::TimePoint(TimeEncoding::NanosecondsI64),
            ValueType::Duration => Encoding::Duration(TimeEncoding::NanosecondsI64),
            ValueType::Date => Encoding::Date,
            ValueType::Depth => return None,
            ValueType::RelativeDepth => Encoding::RelativeDepth(FloatWidth::F64),
            ValueType::Vector2 => Encoding::Vector2(FloatWidth::F64),
            ValueType::Vector3 => Encoding::Vector3(FloatWidth::F64),
            ValueType::Vector4 => Encoding::Vector4(FloatWidth::F64),
            ValueType::IntVector2 => Encoding::IntVector2(IntWidth::I64),
            ValueType::IntVector3 => Encoding::IntVector3(IntWidth::I64),
            ValueType::IntVector4 => Encoding::IntVector4(IntWidth::I64),
            ValueType::Matrix3 => Encoding::Matrix3(FloatWidth::F64),
            ValueType::Matrix4 => Encoding::Matrix4(FloatWidth::F64),
        })
    }
}

impl Encoding {
    /// The 32-bit encoding a shader holds a value of `value_type` in, for a ValueType whose
    /// encoding is only its width (`ValueType::has_encoding_choice`): a ValueType with a choice
    /// declares it (`DeclaredEncoding`). A 2D length or position is in `LengthUnit::SceneUnits`;
    /// an Enum is the number of its option, which a uniform write converts it into. `None` for one
    /// with a choice and for a ValueType no shader holds.
    pub fn of_shader_value(value_type: ValueType) -> Option<Encoding> {
        use FloatWidth::F32;
        Some(match value_type {
            ValueType::Number => Encoding::Number(F32),
            // An option by its number (`EnumOption::as_int`), as an ISF's `long` reads it.
            ValueType::Integer | ValueType::Index | ValueType::Enum => {
                Encoding::Integer(IntWidth::I32)
            }
            ValueType::Percentage => Encoding::Percentage(ChannelWidth::F32),
            ValueType::SignedPercentage => Encoding::SignedPercentage(SignedPercentageWidth::F32),
            ValueType::Opacity => Encoding::Opacity(ChannelWidth::F32),
            // A uniform block forbids `bool`.
            ValueType::Bool => Encoding::Bool(BoolWidth::U32),
            ValueType::Event => Encoding::Event(BoolWidth::U32),
            ValueType::SignedDistance => Encoding::SignedDistance(F32),
            ValueType::Direction2D => Encoding::Direction2D(F32),
            ValueType::Frequency => Encoding::Frequency(F32),
            ValueType::RelativeDepth => Encoding::RelativeDepth(F32),
            ValueType::Vector2 => Encoding::Vector2(F32),
            ValueType::Vector3 => Encoding::Vector3(F32),
            ValueType::Vector4 => Encoding::Vector4(F32),
            ValueType::Rotation3D => Encoding::Rotation3D(F32),
            ValueType::IntVector2 => Encoding::IntVector2(IntWidth::I32),
            ValueType::IntVector3 => Encoding::IntVector3(IntWidth::I32),
            ValueType::IntVector4 => Encoding::IntVector4(IntWidth::I32),
            ValueType::Matrix3 => Encoding::Matrix3(F32),
            ValueType::Matrix4 => Encoding::Matrix4(F32),
            ValueType::Color
            | ValueType::Radiance
            | ValueType::Angle
            | ValueType::Rotation2D
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Direction3D => return None,
            // TODO(Slots) in the unit each declares, once step 5b designs the length units
            // (`LengthUnit`): all in `LengthUnit::SceneUnits` until then, as their values are.
            ValueType::Position3D => Encoding::Position3D {
                width: F32,
                unit: LengthUnit::SceneUnits,
                space: CoordinateSpace::World,
            },
            ValueType::Length => Encoding::Length {
                width: F32,
                unit: LengthUnit::SceneUnits,
            },
            ValueType::Position2D => Encoding::Position2D {
                width: F32,
                unit: LengthUnit::SceneUnits,
            },
            ValueType::Displacement2D => Encoding::Displacement2D {
                width: F32,
                unit: LengthUnit::SceneUnits,
            },
            ValueType::Displacement3D => Encoding::Displacement3D {
                width: F32,
                unit: LengthUnit::SceneUnits,
            },
            ValueType::Size2D => Encoding::Size2D {
                width: F32,
                unit: LengthUnit::SceneUnits,
            },
            ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::ImageSize
            | ValueType::ImageEncoding
            | ValueType::Date
            | ValueType::Depth => return None,
        })
    }
}

impl FloatWidth {
    /// The same width, as a channel.
    pub fn as_channel_width(self) -> ChannelWidth {
        match self {
            FloatWidth::F16 => ChannelWidth::F16,
            FloatWidth::F32 => ChannelWidth::F32,
            FloatWidth::F64 => ChannelWidth::F64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_encoding_stores_its_own_kind_only() {
        assert!(Encoding::Number(FloatWidth::F32).stores(&ValueType::Number));
        assert!(!Encoding::Number(FloatWidth::F32).stores(&ValueType::Integer));
        assert!(Encoding::Enum.stores(&ValueType::Enum));
        let light = Encoding::Radiance {
            width: FloatWidth::F16,
            unit: RadianceUnit::Relative,
            alpha: AlphaEncoding::Straight,
        };
        assert!(!light.stores(&ValueType::Color));
    }

    /// A value's encoding stores its own ValueType, so a CPU value pin accepting
    /// it (`Accepts::of_cpu_value`) reads what arrives as it is.
    #[test]
    fn a_value_holds_an_encoding_of_its_own_kind() {
        use strum::IntoEnumIterator;
        for value_type in ValueType::iter() {
            if let Some(encoding) = Encoding::of_cpu_value(value_type) {
                assert!(
                    encoding.stores(&value_type),
                    "{value_type:?} held as {encoding:?}"
                );
            }
        }
    }

    /// A ValueType a shader holds without declaring how is held in 32 bits, in an encoding of its
    /// own ValueType - an Enum as its option's number.
    #[test]
    fn a_shader_value_is_held_in_32_bits_of_its_own_kind() {
        use strum::IntoEnumIterator;
        for value_type in ValueType::iter() {
            if let Some(encoding) = Encoding::of_shader_value(value_type) {
                assert!(
                    encoding.stores(&value_type) || value_type == ValueType::Enum,
                    "{value_type:?} as {encoding:?}"
                );
                assert!(!value_type.has_encoding_choice(), "{value_type:?}");
            }
        }
    }

    /// Seconds in two widths are one unit; nanoseconds and seconds are two,
    /// which a copy would misread.
    #[test]
    fn nanoseconds_and_seconds_differ_in_more_than_storage() {
        let seconds = |width| Encoding::Duration(TimeEncoding::Seconds(width));
        assert!(seconds(FloatWidth::F32).differs_only_in_storage(&seconds(FloatWidth::F64)));
        assert!(
            !Encoding::Duration(TimeEncoding::NanosecondsI64)
                .differs_only_in_storage(&seconds(FloatWidth::F32))
        );
    }

    /// A direction mapped into 8 bits and one stored as floats in the same
    /// space differ only in how each texel is stored; one in another space
    /// holds other values.
    #[test]
    fn only_storage_differs_between_two_directions_of_one_space() {
        let direction = |storage, space| Encoding::Direction3D { storage, space };
        let mapped = direction(
            DirectionStorage::Mapped(ChannelWidth::U8),
            CoordinateSpace::Tangent,
        );
        assert!(mapped.differs_only_in_storage(&direction(
            DirectionStorage::Float(FloatWidth::F16),
            CoordinateSpace::Tangent
        )));
        assert!(!mapped.differs_only_in_storage(&direction(
            DirectionStorage::Mapped(ChannelWidth::U8),
            CoordinateSpace::World
        )));
        assert!(!mapped.differs_only_in_storage(&Encoding::Vector3(FloatWidth::F16)));
    }
}
