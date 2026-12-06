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

// TODO(Slots) the length units the HirNodes need are settled by step 5b2's unit design (`Length Unit.md`), which replaces `SceneUnits`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum LengthUnit {
    Pixels,
    Meters,
    /// Provisional: the one frame every 2D length and position is in until step 5b2 designs the
    /// units. The frame a ValueFunction of a `Position2D` is evaluated in where it is baked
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
    /// constrained: floats hold any number; an integer format, integers (a truth value an unsigned
    /// one); a unorm format, values in [0, 1] only - a percentage, an opacity, a colour in range
    /// (`ColorRange::InRange`), a direction mapped into it (`DirectionRemap::HalfOffset`, which
    /// nothing but a unorm holds) -, a snorm one a signed percentage; a linear colour never in
    /// 8 bits, which band its dark tones; nanoseconds only a 64-bit integer. A user error saying
    /// why; a text, a path, a date and an image's encoding sit in no format.
    /// See `325-Encodings and Formats.md`.
    pub fn admits(&self, format: &Format) -> Result<()> {
        let refused = |why: &str| {
            Err(user_error!(
                "a {} stored as {format:?}: {why}",
                self.value_type().label()
            ))
        };
        if format.order == ChannelOrder::Bgra && !matches!(self, Encoding::Color { .. }) {
            return refused("only a colour's channels are ordered BGRA");
        }
        let unorm_or_snorm = |normalisation| {
            format.normalised == normalisation
                && format.packing == Packing::None
                && matches!(format.bits, Bits::Eight | Bits::Sixteen)
        };
        match self {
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
            } => {
                if !format.is_float() {
                    return refused("its numbers need a float format");
                }
            }
            Encoding::Integer
            | Encoding::IntVector2
            | Encoding::IntVector3
            | Encoding::IntVector4
            | Encoding::ImageSize
            | Encoding::Enum => {
                if !format.is_integer() {
                    return refused("its integers need an integer format");
                }
            }
            Encoding::Bool | Encoding::Event => {
                if !(format.is_integer() && format.scalar == Scalar::Uint) {
                    return refused("a truth value needs an unsigned integer format");
                }
            }
            Encoding::Percentage | Encoding::Opacity => {
                if !(format.is_float() || unorm_or_snorm(Normalisation::Unorm)) {
                    return refused("it needs a float format, or a unorm one of 8 or 16 bits");
                }
            }
            Encoding::SignedPercentage => {
                if !(format.is_float() || unorm_or_snorm(Normalisation::Snorm)) {
                    return refused("it needs a float format, or a snorm one of 8 or 16 bits");
                }
            }
            Encoding::Direction3D {
                remap: DirectionRemap::HalfOffset,
                ..
            } => {
                if !unorm_or_snorm(Normalisation::Unorm) {
                    return refused("a direction mapped into [0, 1] is stored in a unorm format");
                }
            }
            Encoding::TimePoint {
                unit: TimeEncodingUnit::Nanoseconds,
            }
            | Encoding::Duration {
                unit: TimeEncodingUnit::Nanoseconds,
            } => {
                if *format != Format::I64 {
                    return refused("nanoseconds need a 64-bit integer");
                }
            }
            Encoding::Depth => {
                if !(*format == Format::UNORM16 || *format == Format::F32) {
                    return refused("a depth is stored in 16-bit unorm or 32-bit floats");
                }
            }
            Encoding::Color {
                transfer, range, ..
            } => return color_admits(*transfer, *range, format),
            Encoding::Text
            | Encoding::RichText
            | Encoding::Path
            | Encoding::Date
            | Encoding::ImageEncoding => return refused("it sits in no format"),
        }
        Ok(())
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

impl Encoding {
    /// The encoding a CPU `Value` of `value_type` holds its value in: there is one per ValueType,
    /// a `Value` carrying no encoding at runtime (its format is `Format::of_cpu_value`'s). A 2D
    /// length or position is in `LengthUnit::SceneUnits`; `None` for a depth, which no `Value`
    /// holds.
    pub fn of_cpu_value(value_type: ValueType) -> Option<Encoding> {
        use crate::prelude::{ColorValue, RadianceValue};
        let unit = LengthUnit::SceneUnits;
        Some(match value_type {
            ValueType::Number => Encoding::Number,
            ValueType::Integer | ValueType::Index => Encoding::Integer,
            ValueType::Percentage => Encoding::Percentage,
            ValueType::SignedPercentage => Encoding::SignedPercentage,
            ValueType::Opacity => Encoding::Opacity,
            ValueType::Bool => Encoding::Bool,
            ValueType::Text => Encoding::Text,
            ValueType::RichText => Encoding::RichText,
            ValueType::Path => Encoding::Path,
            ValueType::Enum => Encoding::Enum,
            ValueType::Event => Encoding::Event,
            ValueType::Color => ColorValue::ENCODING,
            ValueType::Radiance => RadianceValue::ENCODING,
            ValueType::Angle => Encoding::Angle {
                unit: AngleUnit::Radians,
            },
            ValueType::Rotation2D => Encoding::Rotation2D {
                unit: AngleUnit::Radians,
            },
            ValueType::Rotation3D => Encoding::Rotation3D,
            ValueType::Length => Encoding::Length { unit },
            ValueType::Position2D => Encoding::Position2D { unit },
            ValueType::Displacement2D => Encoding::Displacement2D { unit },
            ValueType::Displacement3D => Encoding::Displacement3D { unit },
            ValueType::Size2D => Encoding::Size2D { unit },
            ValueType::Position3D => Encoding::Position3D {
                unit,
                frame: CoordinateFrame::World,
            },
            ValueType::SignedDistance => Encoding::SignedDistance,
            ValueType::Direction2D => Encoding::Direction2D,
            // A value set on an input is in the scene's frame.
            ValueType::Direction3D => Encoding::Direction3D {
                frame: CoordinateFrame::World,
                remap: DirectionRemap::None,
            },
            ValueType::Frequency => Encoding::Frequency,
            ValueType::ImageSize => Encoding::ImageSize,
            ValueType::ImageEncoding => Encoding::ImageEncoding,
            ValueType::TimePoint => Encoding::TimePoint {
                unit: TimeEncodingUnit::Nanoseconds,
            },
            ValueType::Duration => Encoding::Duration {
                unit: TimeEncodingUnit::Nanoseconds,
            },
            ValueType::Date => Encoding::Date,
            ValueType::Depth => return None,
            ValueType::RelativeDepth => Encoding::RelativeDepth,
            ValueType::Vector2 => Encoding::Vector2,
            ValueType::Vector3 => Encoding::Vector3,
            ValueType::Vector4 => Encoding::Vector4,
            ValueType::IntVector2 => Encoding::IntVector2,
            ValueType::IntVector3 => Encoding::IntVector3,
            ValueType::IntVector4 => Encoding::IntVector4,
            ValueType::Matrix3 => Encoding::Matrix3,
            ValueType::Matrix4 => Encoding::Matrix4,
        })
    }

    /// The encoding a shader holds a value of `value_type` in, for a ValueType whose encoding has
    /// no choice (`ValueType::has_encoding_choice`): a ValueType with a choice declares it
    /// (`DeclaredEncoding`). A 2D length or position is in `LengthUnit::SceneUnits`; an Enum is
    /// the number of its option, which a uniform write converts it into. `None` for one with a
    /// choice and for a ValueType no shader holds. Its format is `Format::of_shader_value`'s.
    pub fn of_shader_value(value_type: ValueType) -> Option<Encoding> {
        let unit = LengthUnit::SceneUnits;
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
            // TODO(Slots) in the unit each declares, once step 5b2 designs the length units
            // (`LengthUnit`): all in `LengthUnit::SceneUnits` until then, as their values are.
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

impl Format {
    /// The format a CPU `Value` of `value_type` holds its numbers in: 64-bit, but a colour's
    /// channels (`ColorValue`'s `f32`s), an image size's (`u32`s) and a truth value's byte.
    /// `None` for a ValueType whose value is no numbers (a text) and for a depth.
    pub fn of_cpu_value(value_type: ValueType) -> Option<Format> {
        Some(match value_type {
            ValueType::Number
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Angle
            | ValueType::Rotation2D
            | ValueType::Rotation3D
            | ValueType::Length
            | ValueType::Position2D
            | ValueType::Position3D
            | ValueType::Displacement2D
            | ValueType::Displacement3D
            | ValueType::Size2D
            | ValueType::SignedDistance
            | ValueType::Direction2D
            | ValueType::Direction3D
            | ValueType::Frequency
            | ValueType::RelativeDepth
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4
            | ValueType::Matrix3
            | ValueType::Matrix4 => Format::F64,
            ValueType::Integer
            | ValueType::Index
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4 => Format::I64,
            ValueType::Color | ValueType::Radiance => Format::F32,
            ValueType::ImageSize => Format::U32,
            ValueType::Bool | ValueType::Event => Format::U8,
            ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Enum
            | ValueType::ImageEncoding
            | ValueType::Date
            | ValueType::Depth => return None,
        })
    }

    /// The 32-bit format a shader holds a value of `value_type` in: a float, an `i32` for an
    /// integer (an Enum's option's number), a `u32` for a truth value, as a uniform block forbids
    /// `bool`. `None` for a ValueType no shader holds.
    pub fn of_shader_value(value_type: ValueType) -> Option<Format> {
        Some(match value_type {
            ValueType::Number
            | ValueType::Percentage
            | ValueType::SignedPercentage
            | ValueType::Opacity
            | ValueType::Color
            | ValueType::Radiance
            | ValueType::Angle
            | ValueType::Rotation2D
            | ValueType::Rotation3D
            | ValueType::Length
            | ValueType::Position2D
            | ValueType::Position3D
            | ValueType::Displacement2D
            | ValueType::Displacement3D
            | ValueType::Size2D
            | ValueType::SignedDistance
            | ValueType::Direction2D
            | ValueType::Direction3D
            | ValueType::Frequency
            | ValueType::RelativeDepth
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4
            | ValueType::Matrix3
            | ValueType::Matrix4 => Format::F32,
            ValueType::Integer
            | ValueType::Index
            | ValueType::Enum
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4 => Format::I32,
            ValueType::Bool | ValueType::Event => Format::U32,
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

    #[test]
    fn an_encoding_stores_its_own_kind_only() {
        assert!(Encoding::Number.stores(&ValueType::Number));
        assert!(!Encoding::Number.stores(&ValueType::Integer));
        assert!(Encoding::Enum.stores(&ValueType::Enum));
        let light = Encoding::Radiance {
            unit: RadianceUnit::Relative,
            alpha: AlphaEncoding::Straight,
        };
        assert!(!light.stores(&ValueType::Color));
    }

    /// A value's encoding stores its own ValueType, so a CPU value pin accepting
    /// it (`AcceptedEncodings::of_cpu_value`) reads what arrives as it is; its format admits it.
    #[test]
    fn a_value_holds_an_encoding_of_its_own_kind() {
        use strum::IntoEnumIterator;
        for value_type in ValueType::iter() {
            if let Some(encoding) = Encoding::of_cpu_value(value_type) {
                assert!(
                    encoding.stores(&value_type),
                    "{value_type:?} held as {encoding:?}"
                );
                if let Some(format) = Format::of_cpu_value(value_type) {
                    assert!(encoding.admits(&format).is_ok(), "{value_type:?}");
                }
            }
        }
    }

    /// A ValueType a shader holds without declaring how is held in an encoding of its own
    /// ValueType - an Enum as its option's number -, in a 32-bit format admitting it.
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
                let format = Format::of_shader_value(value_type).unwrap();
                assert_eq!(format.bits, Bits::ThirtyTwo);
                assert!(encoding.admits(&format).is_ok(), "{value_type:?}");
            }
        }
    }

    fn color(transfer: Transfer, range: ColorRange) -> Encoding {
        Encoding::Color {
            transfer,
            alpha: AlphaEncoding::Straight,
            range,
        }
    }

    /// A linear colour in 8 bits would band, an overshoot doesn't fit a unorm format, a
    /// nanosecond count needs 64 integer bits: each refused.
    #[test]
    fn a_format_refuses_what_it_cannot_hold_faithfully() {
        use ColorRange::{InRange, Overshoot};
        assert!(
            color(Transfer::Linear, InRange)
                .admits(&Format::UNORM8)
                .is_err()
        );
        assert!(
            color(Transfer::Srgb, Overshoot)
                .admits(&Format::UNORM8)
                .is_err()
        );
        assert!(
            color(Transfer::Srgb, Overshoot)
                .admits(&Format::UNORM16)
                .is_err()
        );
        let nanoseconds = Encoding::Duration {
            unit: TimeEncodingUnit::Nanoseconds,
        };
        assert!(nanoseconds.admits(&Format::F64).is_err());
        assert!(nanoseconds.admits(&Format::I32).is_err());
        let mapped = Encoding::Direction3D {
            frame: CoordinateFrame::Tangent,
            remap: DirectionRemap::HalfOffset,
        };
        assert!(mapped.admits(&Format::F16).is_err());
        assert!(Encoding::Number.admits(&Format::I32).is_err());
        assert!(Encoding::Integer.admits(&Format::F32).is_err());
        assert!(Encoding::Bool.admits(&Format::I32).is_err());
        assert!(Encoding::Text.admits(&Format::U8).is_err());
    }

    /// The pairs stored everywhere today are admitted.
    #[test]
    fn a_format_admits_the_usual_pairs() {
        use ColorRange::{InRange, Overshoot};
        let admitted = [
            (color(Transfer::Srgb, InRange), Format::UNORM8),
            (color(Transfer::Linear, InRange), Format::UNORM16),
            (color(Transfer::Linear, Overshoot), Format::F16),
            (color(Transfer::Srgb, Overshoot), Format::F32),
            (
                Encoding::Radiance {
                    unit: RadianceUnit::Relative,
                    alpha: AlphaEncoding::Premultiplied,
                },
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
            assert!(
                encoding.admits(&format).is_ok(),
                "{encoding:?} in {format:?}"
            );
        }
    }
}
