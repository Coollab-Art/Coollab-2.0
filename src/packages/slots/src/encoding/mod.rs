use crate::ValueType;
use serde::{Deserialize, Serialize};
use utils::{Result, user_error};

mod color;
mod format;
mod narrowing;
mod stored;

pub use color::*;
pub use format::*;
pub use narrowing::*;
pub use stored::*;

/// What the numbers of a value of one ValueType mean: that ValueType's own parameters (a unit,
/// a colour's transfer and alpha), never how they sit in memory, which is its `Format`. One
/// variant per ValueType, so an encoding of another ValueType's values cannot be written. A
/// stored value is described by both (`Stored`), the pairs a format holds checked in one place
/// (`Encoding::admits`). See `325-Encodings and Formats.md`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Encoding {
    Number,
    Integer,
    Percentage,
    SignedPercentage,
    Opacity,
    Bool,
    Text,
    RichText,
    Path,
    Enum,
    Event,
    Color {
        transfer: Transfer,
        alpha: AlphaEncoding,
        range: ColorRange,
    },
    /// Always linear, in Rec. 709 primaries: a transfer function means
    /// nothing for `Radiance`.
    Radiance {
        unit: RadianceUnit,
        alpha: AlphaEncoding,
    },
    Angle {
        unit: AngleUnit,
    },
    Length {
        unit: LengthUnit,
    },
    // TODO(Slots) in its position's unit, once the length units are designed (`LengthUnit`).
    SignedDistance,
    Position2D {
        unit: LengthUnit,
    },
    Position3D {
        unit: LengthUnit,
        frame: CoordinateFrame,
    },
    Displacement2D {
        unit: LengthUnit,
    },
    Displacement3D {
        unit: LengthUnit,
    },
    Direction2D,
    Direction3D {
        frame: CoordinateFrame,
        remap: DirectionRemap,
    },
    Rotation2D {
        unit: AngleUnit,
    },
    /// A unit quaternion, `x, y, z, w`: a `vec4f` in a shader.
    Rotation3D,
    /// In hertz.
    Frequency,
    Size2D {
        unit: LengthUnit,
    },
    ImageSize,
    TimePoint {
        unit: TimeEncodingUnit,
    },
    Duration {
        unit: TimeEncodingUnit,
    },
    Date,
    Depth,
    RelativeDepth,
    ImageEncoding,
    Vector2,
    Vector3,
    Vector4,
    IntVector2,
    IntVector3,
    IntVector4,
    Matrix3,
    Matrix4,
}

/// What a time or a duration is counted in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum TimeEncodingUnit {
    /// In a float, which only resolves about 8 ms after a day in 32 bits.
    Seconds,
    /// In a 64-bit integer: exact.
    Nanoseconds,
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

// TODO(Slots) the length units the HirNodes need are settled by the unit design (`Length Unit.md`), which replaces `SceneUnits`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum LengthUnit {
    Pixels,
    Meters,
    /// Provisional: the one frame every 2D length and position is in until the units are designed
    /// (`Length Unit.md`). The frame a ValueFunction of a `Position2D` is evaluated in where it is baked
    /// (`compiler::gpu_helpers::HirBake`), and the particle sprites are drawn in: `y` from -1 at
    /// the bottom of the image to 1 at its top, `x` as far as the aspect takes it. A length of 1
    /// is half the image's height, and a disk is round at any aspect.
    SceneUnits,
}

/// How a direction's components, each in [-1, 1], are written.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum DirectionRemap {
    /// As they are.
    None,
    /// Mapped into [0, 1], `v * 0.5 + 0.5`, so a unorm format holds them: a normal map.
    HalfOffset,
}

/// The frame a position or a direction is expressed in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum CoordinateFrame {
    /// The scene's: a G-buffer's normals and positions.
    World,
    /// A surface's, its z along the surface normal: a material's normal map.
    Tangent,
}

impl Encoding {
    /// Whether `format` holds values of this encoding faithfully, the one place the pairs are
    /// constrained: a unorm format holds values in [0, 1] only, so a percentage but never a
    /// colour past 1. See `325-Encodings and Formats.md`.
    pub const fn admits(&self, format: &Format) -> bool {
        self.refusal(format).is_none()
    }

    /// [`Self::admits`], a user error saying why not.
    pub fn verify_admits(&self, format: &Format) -> Result<()> {
        match self.refusal(format) {
            None => Ok(()),
            Some(Refusal { why, fix }) => Err(user_error!(
                "a {} stored as {format}: {why}",
                self.value_type().label()
            )
            .fix(fix)),
        }
    }

    /// Why `format` doesn't hold values of this encoding faithfully, if it doesn't: floats hold
    /// any number; an integer format, integers (a truth value an unsigned one); a unorm format,
    /// values in [0, 1] only - a percentage, an opacity, a direction mapped into it
    /// (`DirectionRemap::HalfOffset`, which nothing but a unorm holds) -, a snorm one a signed
    /// percentage; a colour, `color_refusal`'s; nanoseconds only a 64-bit integer; a text, a
    /// path, a date and an image's storage sit in no format.
    const fn refusal(&self, format: &Format) -> Option<Refusal> {
        if matches!(format.order, ChannelOrder::Bgra) && !matches!(self, Encoding::Color { .. }) {
            return Some(Refusal {
                why: "only a colour's channels are ordered BGRA",
                fix: "store it in RGBA order",
            });
        }
        let (admitted, refusal) = match self {
            Encoding::Number
            | Encoding::Angle { .. }
            | Encoding::Length { .. }
            | Encoding::SignedDistance
            | Encoding::Position2D { .. }
            | Encoding::Position3D { .. }
            | Encoding::Displacement2D { .. }
            | Encoding::Displacement3D { .. }
            | Encoding::Direction2D
            | Encoding::Rotation2D { .. }
            | Encoding::Rotation3D
            | Encoding::Frequency
            | Encoding::Size2D { .. }
            | Encoding::RelativeDepth
            | Encoding::Vector2
            | Encoding::Vector3
            | Encoding::Vector4
            | Encoding::Matrix3
            | Encoding::Matrix4
            | Encoding::Radiance { .. }
            | Encoding::Direction3D {
                remap: DirectionRemap::None,
                ..
            }
            | Encoding::TimePoint {
                unit: TimeEncodingUnit::Seconds,
            }
            | Encoding::Duration {
                unit: TimeEncodingUnit::Seconds,
            } => (
                format.is_float(),
                Refusal {
                    why: "its numbers need a float format",
                    fix: "store it as floats",
                },
            ),
            Encoding::Integer
            | Encoding::IntVector2
            | Encoding::IntVector3
            | Encoding::IntVector4
            | Encoding::ImageSize
            | Encoding::Enum => (
                format.is_integer(),
                Refusal {
                    why: "its integers need an integer format",
                    fix: "store it as integers",
                },
            ),
            Encoding::Bool | Encoding::Event => (
                format.is_unsigned_integer(),
                Refusal {
                    why: "a truth value needs an unsigned integer format",
                    fix: "store it as unsigned integers",
                },
            ),
            Encoding::Percentage | Encoding::Opacity => (
                format.is_float() || format.is_normalised_as(Normalisation::Unorm),
                Refusal {
                    why: "it needs a float format, or a unorm one of 8 or 16 bits",
                    fix: "store it as floats, or as 8 or 16-bit unorm",
                },
            ),
            Encoding::SignedPercentage => (
                format.is_float() || format.is_normalised_as(Normalisation::Snorm),
                Refusal {
                    why: "it needs a float format, or a snorm one of 8 or 16 bits",
                    fix: "store it as floats, or as 8 or 16-bit snorm",
                },
            ),
            Encoding::Direction3D {
                remap: DirectionRemap::HalfOffset,
                ..
            } => (
                format.is_normalised_as(Normalisation::Unorm),
                Refusal {
                    why: "a direction mapped into [0, 1] is stored in a unorm format",
                    fix: "store it as 8 or 16-bit unorm, or unmapped as floats",
                },
            ),
            Encoding::TimePoint {
                unit: TimeEncodingUnit::Nanoseconds,
            }
            | Encoding::Duration {
                unit: TimeEncodingUnit::Nanoseconds,
            } => (
                format.equals(&Format::I64),
                Refusal {
                    why: "nanoseconds need a 64-bit integer",
                    fix: "store it as 64-bit integers, or in seconds as floats",
                },
            ),
            Encoding::Depth => (
                format.equals(&Format::UNORM16) || format.equals(&Format::F32),
                Refusal {
                    why: "a depth is stored in 16-bit unorm or 32-bit floats",
                    fix: "store it as 16-bit unorm or 32-bit floats",
                },
            ),
            Encoding::Color {
                transfer,
                alpha,
                range,
            } => return color_refusal(*transfer, *alpha, *range, format),
            Encoding::Text
            | Encoding::RichText
            | Encoding::Path
            | Encoding::Date
            | Encoding::ImageEncoding => (
                false,
                Refusal {
                    why: "it sits in no format",
                    fix: "hold it as a value of its own",
                },
            ),
        };
        if admitted { None } else { Some(refusal) }
    }

    /// Whether a value of this encoding sits in any format: all but a text, a path, a date and
    /// an image's storage, held as values of their own.
    pub const fn sits_in_a_format(&self) -> bool {
        !matches!(
            self,
            Encoding::Text
                | Encoding::RichText
                | Encoding::Path
                | Encoding::Date
                | Encoding::ImageEncoding
        )
    }

    /// Whether a plain number is a value of this encoding as it is, in its
    /// unit: an opacity, a duration in seconds, a 2D rotation in radians -
    /// what a CSV's column of numbers stands for.
    pub fn holds_plain_numbers(&self) -> bool {
        matches!(
            self,
            Encoding::Percentage
                | Encoding::Opacity
                | Encoding::Duration {
                    unit: TimeEncodingUnit::Seconds
                }
                | Encoding::Rotation2D {
                    unit: AngleUnit::Radians,
                }
        )
    }

    /// Whether this encoding stores values of `value_type`, as `value_type` is held
    /// ([`ValueType::held_as`]: an `Index` in an integer one).
    pub fn stores(&self, value_type: &ValueType) -> bool {
        self.value_type() == value_type.held_as()
    }

    /// The ValueType this encoding stores.
    pub fn value_type(&self) -> ValueType {
        match self {
            Encoding::Number => ValueType::Number,
            Encoding::Integer => ValueType::Integer,
            Encoding::Percentage => ValueType::Percentage,
            Encoding::SignedPercentage => ValueType::SignedPercentage,
            Encoding::Opacity => ValueType::Opacity,
            Encoding::Bool => ValueType::Bool,
            Encoding::Text => ValueType::Text,
            Encoding::RichText => ValueType::RichText,
            Encoding::Path => ValueType::Path,
            Encoding::Enum => ValueType::Enum,
            Encoding::Event => ValueType::Event,
            Encoding::Color { .. } => ValueType::Color,
            Encoding::Radiance { .. } => ValueType::Radiance,
            Encoding::Angle { .. } => ValueType::Angle,
            Encoding::Length { .. } => ValueType::Length,
            Encoding::SignedDistance => ValueType::SignedDistance,
            Encoding::Position2D { .. } => ValueType::Position2D,
            Encoding::Position3D { .. } => ValueType::Position3D,
            Encoding::Displacement2D { .. } => ValueType::Displacement2D,
            Encoding::Displacement3D { .. } => ValueType::Displacement3D,
            Encoding::Direction2D => ValueType::Direction2D,
            Encoding::Direction3D { .. } => ValueType::Direction3D,
            Encoding::Rotation2D { .. } => ValueType::Rotation2D,
            Encoding::Rotation3D => ValueType::Rotation3D,
            Encoding::Frequency => ValueType::Frequency,
            Encoding::Size2D { .. } => ValueType::Size2D,
            Encoding::ImageSize => ValueType::ImageSize,
            Encoding::TimePoint { .. } => ValueType::TimePoint,
            Encoding::Duration { .. } => ValueType::Duration,
            Encoding::Date => ValueType::Date,
            Encoding::Depth => ValueType::Depth,
            Encoding::RelativeDepth => ValueType::RelativeDepth,
            Encoding::ImageEncoding => ValueType::ImageEncoding,
            Encoding::Vector2 => ValueType::Vector2,
            Encoding::Vector3 => ValueType::Vector3,
            Encoding::Vector4 => ValueType::Vector4,
            Encoding::IntVector2 => ValueType::IntVector2,
            Encoding::IntVector3 => ValueType::IntVector3,
            Encoding::IntVector4 => ValueType::IntVector4,
            Encoding::Matrix3 => ValueType::Matrix3,
            Encoding::Matrix4 => ValueType::Matrix4,
        }
    }
}

/// Why a format doesn't hold an encoding, and what to store it in instead (`Encoding::admits`).
#[derive(Clone, Copy, Debug)]
struct Refusal {
    why: &'static str,
    fix: &'static str,
}

/// `encoding` stored as `format`, a pair checked when the build evaluates it.
macro_rules! stored {
    ($encoding:expr, $format:expr) => {
        Held::Stored(const { Stored::admitted($encoding, $format) })
    };
}

/// The unit a CPU and a shader value of a 2D length or position is in.
const VALUE_LENGTH_UNIT: LengthUnit = LengthUnit::SceneUnits;

impl Held {
    /// How the CPU holds one value of `value_type`, the one place it is said: a `Value` carries
    /// no encoding at runtime. Its numbers in 64 bits, but a colour's channels (`ColorValue`'s
    /// `f32`s), an image size's (`u32`s) and a truth value's byte; by its encoding alone for a
    /// ValueType whose value is no numbers (a text). A 2D length or position is in
    /// `LengthUnit::SceneUnits`; `None` for a depth, which no `Value` holds.
    pub fn of_cpu_value(value_type: ValueType) -> Option<Held> {
        use crate::prelude::{ColorValue, RadianceValue};
        const UNIT: LengthUnit = VALUE_LENGTH_UNIT;
        const RADIANS: AngleUnit = AngleUnit::Radians;
        const NANOSECONDS: TimeEncodingUnit = TimeEncodingUnit::Nanoseconds;
        Some(match value_type {
            ValueType::Number => stored!(Encoding::Number, Format::F64),
            ValueType::Integer | ValueType::Index => stored!(Encoding::Integer, Format::I64),
            ValueType::Percentage => stored!(Encoding::Percentage, Format::F64),
            ValueType::SignedPercentage => stored!(Encoding::SignedPercentage, Format::F64),
            ValueType::Opacity => stored!(Encoding::Opacity, Format::F64),
            ValueType::Bool => stored!(Encoding::Bool, Format::U8),
            ValueType::Event => stored!(Encoding::Event, Format::U8),
            ValueType::Text => Held::Value(Encoding::Text),
            ValueType::RichText => Held::Value(Encoding::RichText),
            ValueType::Path => Held::Value(Encoding::Path),
            ValueType::Enum => Held::Value(Encoding::Enum),
            ValueType::Date => Held::Value(Encoding::Date),
            ValueType::ImageEncoding => Held::Value(Encoding::ImageEncoding),
            ValueType::Color => stored!(ColorValue::ENCODING, Format::F32),
            ValueType::Radiance => stored!(RadianceValue::ENCODING, Format::F32),
            ValueType::Angle => stored!(Encoding::Angle { unit: RADIANS }, Format::F64),
            ValueType::Rotation2D => stored!(Encoding::Rotation2D { unit: RADIANS }, Format::F64),
            ValueType::Rotation3D => stored!(Encoding::Rotation3D, Format::F64),
            ValueType::Length => stored!(Encoding::Length { unit: UNIT }, Format::F64),
            ValueType::Position2D => stored!(Encoding::Position2D { unit: UNIT }, Format::F64),
            ValueType::Displacement2D => {
                stored!(Encoding::Displacement2D { unit: UNIT }, Format::F64)
            }
            ValueType::Displacement3D => {
                stored!(Encoding::Displacement3D { unit: UNIT }, Format::F64)
            }
            ValueType::Size2D => stored!(Encoding::Size2D { unit: UNIT }, Format::F64),
            ValueType::Position3D => stored!(
                Encoding::Position3D {
                    unit: UNIT,
                    frame: CoordinateFrame::World,
                },
                Format::F64
            ),
            ValueType::SignedDistance => stored!(Encoding::SignedDistance, Format::F64),
            ValueType::Direction2D => stored!(Encoding::Direction2D, Format::F64),
            // A value set on an input is in the scene's frame.
            ValueType::Direction3D => stored!(
                Encoding::Direction3D {
                    frame: CoordinateFrame::World,
                    remap: DirectionRemap::None,
                },
                Format::F64
            ),
            ValueType::Frequency => stored!(Encoding::Frequency, Format::F64),
            ValueType::ImageSize => stored!(Encoding::ImageSize, Format::U32),
            ValueType::TimePoint => {
                stored!(Encoding::TimePoint { unit: NANOSECONDS }, Format::I64)
            }
            ValueType::Duration => stored!(Encoding::Duration { unit: NANOSECONDS }, Format::I64),
            ValueType::Depth => return None,
            ValueType::RelativeDepth => stored!(Encoding::RelativeDepth, Format::F64),
            ValueType::Vector2 => stored!(Encoding::Vector2, Format::F64),
            ValueType::Vector3 => stored!(Encoding::Vector3, Format::F64),
            ValueType::Vector4 => stored!(Encoding::Vector4, Format::F64),
            ValueType::IntVector2 => stored!(Encoding::IntVector2, Format::I64),
            ValueType::IntVector3 => stored!(Encoding::IntVector3, Format::I64),
            ValueType::IntVector4 => stored!(Encoding::IntVector4, Format::I64),
            ValueType::Matrix3 => stored!(Encoding::Matrix3, Format::F64),
            ValueType::Matrix4 => stored!(Encoding::Matrix4, Format::F64),
        })
    }
}

impl Encoding {
    /// The encoding a CPU `Value` of `value_type` holds its value in (`Held::of_cpu_value`).
    pub fn of_cpu_value(value_type: ValueType) -> Option<Encoding> {
        Held::of_cpu_value(value_type).map(|held| held.encoding())
    }

    /// The encoding a shader holds a value of `value_type` in, for a ValueType whose encoding has
    /// no choice (`ValueType::has_encoding_choice`): a ValueType with a choice declares it
    /// (`DeclaredEncoding`). A 2D length or position is in `LengthUnit::SceneUnits`; an Enum is
    /// the number of its option, which a uniform write converts it into. `None` for one with a
    /// choice and for a ValueType no shader holds. Its format is `Stored::of_shader_encoding`'s.
    pub fn of_shader_value(value_type: ValueType) -> Option<Encoding> {
        let unit = VALUE_LENGTH_UNIT;
        Some(match value_type {
            ValueType::Number => Encoding::Number,
            // An option by its number (`EnumOption::as_int`), as an ISF's `long` reads it.
            ValueType::Integer | ValueType::Index | ValueType::Enum => Encoding::Integer,
            ValueType::Percentage => Encoding::Percentage,
            ValueType::SignedPercentage => Encoding::SignedPercentage,
            ValueType::Opacity => Encoding::Opacity,
            ValueType::Bool => Encoding::Bool,
            ValueType::Event => Encoding::Event,
            ValueType::SignedDistance => Encoding::SignedDistance,
            ValueType::Direction2D => Encoding::Direction2D,
            ValueType::Frequency => Encoding::Frequency,
            ValueType::RelativeDepth => Encoding::RelativeDepth,
            ValueType::Vector2 => Encoding::Vector2,
            ValueType::Vector3 => Encoding::Vector3,
            ValueType::Vector4 => Encoding::Vector4,
            ValueType::Rotation3D => Encoding::Rotation3D,
            ValueType::IntVector2 => Encoding::IntVector2,
            ValueType::IntVector3 => Encoding::IntVector3,
            ValueType::IntVector4 => Encoding::IntVector4,
            ValueType::Matrix3 => Encoding::Matrix3,
            ValueType::Matrix4 => Encoding::Matrix4,
            ValueType::Color
            | ValueType::Radiance
            | ValueType::Angle
            | ValueType::Rotation2D
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Direction3D => return None,
            // TODO(Slots) in the unit each declares, once the length units are designed
            // (`Length Unit.md`): all in `LengthUnit::SceneUnits` until then, as their values are.
            ValueType::Position3D => Encoding::Position3D {
                unit,
                frame: CoordinateFrame::World,
            },
            ValueType::Length => Encoding::Length { unit },
            ValueType::Position2D => Encoding::Position2D { unit },
            ValueType::Displacement2D => Encoding::Displacement2D { unit },
            ValueType::Displacement3D => Encoding::Displacement3D { unit },
            ValueType::Size2D => Encoding::Size2D { unit },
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

#[cfg(test)]
mod tests {
    use super::*;
    use ColorRange::{InRange, Overshoot};
    use strum::IntoEnumIterator;

    #[test]
    fn an_encoding_stores_its_own_kind_only() {
        assert!(Encoding::Number.stores(&ValueType::Number));
        assert!(!Encoding::Number.stores(&ValueType::Integer));
        assert!(Encoding::Enum.stores(&ValueType::Enum));
        let light = Encoding::relative_radiance(AlphaEncoding::Straight);
        assert!(!light.stores(&ValueType::Color));
    }

    /// A value's encoding stores its own ValueType, so a CPU value pin accepting
    /// it (`AcceptedEncodings::of_cpu_value`) reads what arrives as it is.
    #[test]
    fn a_value_holds_an_encoding_of_its_own_kind() {
        for value_type in ValueType::iter() {
            if let Some(held) = Held::of_cpu_value(value_type) {
                assert!(
                    held.encoding().stores(&value_type),
                    "{value_type:?} held as {held:?}"
                );
            }
        }
    }

    /// A ValueType a shader holds without declaring how is held in an encoding of its own
    /// ValueType - an Enum as its option's number -, in a 32-bit format admitting it.
    #[test]
    fn a_shader_value_is_held_in_32_bits_of_its_own_kind() {
        for value_type in ValueType::iter() {
            if let Some(encoding) = Encoding::of_shader_value(value_type) {
                assert!(
                    encoding.stores(&value_type) || value_type == ValueType::Enum,
                    "{value_type:?} as {encoding:?}"
                );
                assert!(!value_type.has_encoding_choice(), "{value_type:?}");
                let stored = Stored::of_shader_encoding(encoding).unwrap();
                assert_eq!(stored.format().bits, Bits::ThirtyTwo);
            }
        }
    }

    /// A linear colour in 8 bits would band, an overshoot doesn't fit a unorm format, a
    /// nanosecond count needs 64 integer bits: each refused.
    #[test]
    fn a_format_refuses_what_it_cannot_hold_faithfully() {
        let srgb = |range| Encoding::color(Transfer::Srgb, AlphaEncoding::Straight, range);
        let linear = Encoding::color(Transfer::Linear, AlphaEncoding::Straight, InRange);
        assert!(!linear.admits(&Format::UNORM8));
        assert!(!srgb(Overshoot).admits(&Format::UNORM8));
        assert!(!srgb(Overshoot).admits(&Format::UNORM16));
        let nanoseconds = Encoding::Duration {
            unit: TimeEncodingUnit::Nanoseconds,
        };
        assert!(!nanoseconds.admits(&Format::F64));
        assert!(!nanoseconds.admits(&Format::I32));
        let mapped = Encoding::Direction3D {
            frame: CoordinateFrame::Tangent,
            remap: DirectionRemap::HalfOffset,
        };
        assert!(!mapped.admits(&Format::F16));
        assert!(!Encoding::Number.admits(&Format::I32));
        assert!(!Encoding::Integer.admits(&Format::F32));
        assert!(!Encoding::Bool.admits(&Format::I32));
        assert!(!Encoding::Text.admits(&Format::U8));
        assert!(Encoding::Text.verify_admits(&Format::U8).is_err());
        let no_alpha_channel = Format {
            packing: Packing::Rg11b10,
            ..Format::F32
        };
        assert!(!srgb(Overshoot).admits(&no_alpha_channel));
        let bgra = Format {
            order: ChannelOrder::Bgra,
            ..Format::F32
        };
        assert!(!Encoding::Vector4.admits(&bgra));
    }

    /// The pairs stored everywhere today are admitted.
    #[test]
    fn a_format_admits_the_usual_pairs() {
        let admitted = [
            (
                Encoding::color(Transfer::Srgb, AlphaEncoding::Straight, InRange),
                Format::UNORM8,
            ),
            (
                Encoding::color(Transfer::Linear, AlphaEncoding::Straight, InRange),
                Format::UNORM16,
            ),
            (
                Encoding::linear_color(AlphaEncoding::Straight),
                Format::F16,
            ),
            (
                Encoding::color(Transfer::Srgb, AlphaEncoding::Opaque, Overshoot),
                Format {
                    packing: Packing::Rg11b10,
                    ..Format::F32
                },
            ),
            (
                Encoding::relative_radiance(AlphaEncoding::Premultiplied),
                Format::F16,
            ),
            (
                Encoding::Direction3D {
                    frame: CoordinateFrame::Tangent,
                    remap: DirectionRemap::HalfOffset,
                },
                Format::UNORM8,
            ),
            (
                Encoding::Duration {
                    unit: TimeEncodingUnit::Nanoseconds,
                },
                Format::I64,
            ),
            (
                Encoding::Duration {
                    unit: TimeEncodingUnit::Seconds,
                },
                Format::F32,
            ),
            (Encoding::Percentage, Format::UNORM8),
            (Encoding::SignedPercentage, Format::SNORM16),
            (Encoding::Integer, Format::U32),
            (Encoding::Bool, Format::U8),
            (Encoding::Depth, Format::F32),
        ];
        for (encoding, format) in admitted {
            assert!(encoding.admits(&format), "{encoding:?} in {format:?}");
        }
    }
}
