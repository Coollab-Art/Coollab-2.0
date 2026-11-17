use crate::{Role, TypeKind};
use serde::{Deserialize, Serialize};

/// How a value of one kind is stored: its width and that kind's own
/// parameters (a unit, a colour space). One variant per kind, so an encoding
/// that cannot hold its kind's values - an `Integer` in a float, a `Color`
/// in 8 bits - cannot be written.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Encoding {
    Number(FloatWidth),
    Integer(IntWidth),
    Normalized(UnitWidth),
    SignedNormalized(SignedUnitWidth),
    Bool,
    Text,
    RichText,
    Path,
    Enum,
    Event,
    SdrColor {
        width: UnitWidth,
        space: ColorSpace,
    },
    Color {
        width: HalfFloatWidth,
        space: ColorSpace,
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
    },
    Displacement2D {
        width: FloatWidth,
        unit: LengthUnit,
    },
    Direction2D(FloatWidth),
    Direction3D(FloatWidth),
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
    Vector2(FloatWidth),
    Vector3(FloatWidth),
    Vector4(FloatWidth),
    IntVector2(IntWidth),
    IntVector3(IntWidth),
    IntVector4(IntWidth),
    Matrix3(FloatWidth),
    Matrix4(FloatWidth),
}

/// An unbounded float.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum FloatWidth {
    F32,
    F64,
}

/// A float that may also be stored in half precision, as a texel is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum HalfFloatWidth {
    F16,
    F32,
    F64,
}

/// A value in [0, 1]: the unorm widths hold exactly that range.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum UnitWidth {
    U8,
    U16,
    F16,
    F32,
    F64,
}

/// A value in [-1, 1]: the snorm widths hold exactly that range.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum SignedUnitWidth {
    I8,
    I16,
    F16,
    F32,
    F64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum IntWidth {
    I32,
    I64,
}

/// The depth formats a GPU stores.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum DepthWidth {
    U16,
    F32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum TimeEncoding {
    /// What time is kept in: an `f32` of seconds only resolves about 8 ms
    /// after a day.
    NanosecondsI64,
    Seconds(FloatWidth),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum ColorSpace {
    Srgb,
    LinearSrgb,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum AngleUnit {
    Radians,
    Degrees,
    Turns,
}

// TODO(Slots) the length units the nodes need (a fraction of the render size's height, as shaders measure?) are settled when the pins switch to slots.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum LengthUnit {
    Pixels,
    Meters,
}

/// What a slot says about encodings: an input, the ones it accepts, best
/// first; an output, the one it produces, when known before running.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Encodings {
    Accepts(Vec<Encoding>),
    Static(Encoding),
    /// Known only from the data (`LoadImage` of a file of unknown colour
    /// space): the data carries it, and a conversion reads it at runtime.
    DecidedAtRuntime,
}

/// What the compiler does where it narrows a value's integer width: the user
/// never picks it, since encodings are invisible to them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Narrowing {
    /// A counter keeps working: `frame_index % n` after the wrap.
    Wrap,
    /// The high half mixed into the low one, so distinct seeds stay distinct.
    Fold,
    /// The nearest representable value.
    Clamp,
}

impl Encoding {
    /// Whether this encoding stores values of `kind`. A `Bundle` has none:
    /// its layout is an encoding of its own.
    pub fn is_of(&self, kind: &TypeKind) -> bool {
        match self {
            Encoding::Number(_) => matches!(kind, TypeKind::Number),
            Encoding::Integer(_) => matches!(kind, TypeKind::Integer),
            Encoding::Normalized(_) => matches!(kind, TypeKind::Normalized),
            Encoding::SignedNormalized(_) => matches!(kind, TypeKind::SignedNormalized),
            Encoding::Bool => matches!(kind, TypeKind::Bool),
            Encoding::Text => matches!(kind, TypeKind::Text),
            Encoding::RichText => matches!(kind, TypeKind::RichText),
            Encoding::Path => matches!(kind, TypeKind::Path),
            Encoding::Enum => matches!(kind, TypeKind::Enum { .. }),
            Encoding::Event => matches!(kind, TypeKind::Event),
            Encoding::SdrColor { .. } => matches!(kind, TypeKind::SdrColor),
            Encoding::Color { .. } => matches!(kind, TypeKind::Color),
            Encoding::Angle { .. } => matches!(kind, TypeKind::Angle),
            Encoding::Phase(_) => matches!(kind, TypeKind::Phase),
            Encoding::Length { .. } => matches!(kind, TypeKind::Length),
            Encoding::Position2D { .. } => matches!(kind, TypeKind::Position2D),
            Encoding::Position3D { .. } => matches!(kind, TypeKind::Position3D),
            Encoding::Displacement2D { .. } => matches!(kind, TypeKind::Displacement2D),
            Encoding::Direction2D(_) => matches!(kind, TypeKind::Direction2D),
            Encoding::Direction3D(_) => matches!(kind, TypeKind::Direction3D),
            Encoding::Rotation2D { .. } => matches!(kind, TypeKind::Rotation2D),
            Encoding::Frequency(_) => matches!(kind, TypeKind::Frequency),
            Encoding::Size2D { .. } => matches!(kind, TypeKind::Size2D),
            Encoding::ImageSize(_) => matches!(kind, TypeKind::ImageSize),
            Encoding::TimePoint(_) => matches!(kind, TypeKind::TimePoint),
            Encoding::Duration(_) => matches!(kind, TypeKind::Duration),
            Encoding::Date => matches!(kind, TypeKind::Date),
            Encoding::Depth(_) => matches!(kind, TypeKind::Depth),
            Encoding::RelativeDepth(_) => matches!(kind, TypeKind::RelativeDepth),
            Encoding::Vector2(_) => matches!(kind, TypeKind::Vector2),
            Encoding::Vector3(_) => matches!(kind, TypeKind::Vector3),
            Encoding::Vector4(_) => matches!(kind, TypeKind::Vector4),
            Encoding::IntVector2(_) => matches!(kind, TypeKind::IntVector2),
            Encoding::IntVector3(_) => matches!(kind, TypeKind::IntVector3),
            Encoding::IntVector4(_) => matches!(kind, TypeKind::IntVector4),
            Encoding::Matrix3(_) => matches!(kind, TypeKind::Matrix3),
            Encoding::Matrix4(_) => matches!(kind, TypeKind::Matrix4),
        }
    }
}

/// How narrowing an integer to 32 bits treats a value that doesn't fit,
/// decided by the role its slot plays.
pub fn narrowing(role: Option<&Role>) -> Narrowing {
    match role {
        Some(Role::FrameIndex) => Narrowing::Wrap,
        Some(Role::Seed) => Narrowing::Fold,
        _ => Narrowing::Clamp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_encoding_belongs_to_its_own_kind_only() {
        assert!(Encoding::Number(FloatWidth::F32).is_of(&TypeKind::Number));
        assert!(!Encoding::Number(FloatWidth::F32).is_of(&TypeKind::Integer));
        assert!(Encoding::Enum.is_of(&TypeKind::Enum { options: vec![] }));
        let color = Encoding::Color {
            width: HalfFloatWidth::F16,
            space: ColorSpace::LinearSrgb,
        };
        assert!(!color.is_of(&TypeKind::SdrColor));
    }

    /// Section C's table: a counter wraps, a seed folds, the rest clamps.
    #[test]
    fn narrowing_depends_on_the_role() {
        assert_eq!(narrowing(Some(&Role::FrameIndex)), Narrowing::Wrap);
        assert_eq!(narrowing(Some(&Role::Seed)), Narrowing::Fold);
        assert_eq!(narrowing(Some(&Role::Intensity)), Narrowing::Clamp);
        assert_eq!(narrowing(None), Narrowing::Clamp);
    }
}
