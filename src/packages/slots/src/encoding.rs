use crate::{Role, TypeKind, TypeKindTag};
use serde::{Deserialize, Serialize};

/// How a value of one kind is stored: its width and that kind's own
/// parameters (a unit, a colour space). One variant per kind, so an encoding
/// that cannot hold its kind's values - an `Integer` in a float, a `Color`
/// in 8 bits - cannot be written. A Bundle has none: its layout is an
/// encoding of its own.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Encoding {
    Number(FloatWidth),
    Integer(IntWidth),
    Normalized(NormalizedWidth),
    SignedNormalized(SignedNormalizedWidth),
    Bool,
    Text,
    RichText,
    Path,
    Enum,
    Event,
    SdrColor {
        width: NormalizedWidth,
        space: ColorSpace,
    },
    Color {
        width: FloatWidth,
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
/// first; an output, the one it produces.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Encodings {
    Accepts(Vec<Encoding>),
    Produces(Encoding),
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
    /// Whether this encoding stores values of `kind`.
    pub fn stores(&self, kind: &TypeKind) -> bool {
        self.kind() == kind.tag()
    }

    fn kind(&self) -> TypeKindTag {
        match self {
            Encoding::Number(_) => TypeKindTag::Number,
            Encoding::Integer(_) => TypeKindTag::Integer,
            Encoding::Normalized(_) => TypeKindTag::Normalized,
            Encoding::SignedNormalized(_) => TypeKindTag::SignedNormalized,
            Encoding::Bool => TypeKindTag::Bool,
            Encoding::Text => TypeKindTag::Text,
            Encoding::RichText => TypeKindTag::RichText,
            Encoding::Path => TypeKindTag::Path,
            Encoding::Enum => TypeKindTag::Enum,
            Encoding::Event => TypeKindTag::Event,
            Encoding::SdrColor { .. } => TypeKindTag::SdrColor,
            Encoding::Color { .. } => TypeKindTag::Color,
            Encoding::Angle { .. } => TypeKindTag::Angle,
            Encoding::Phase(_) => TypeKindTag::Phase,
            Encoding::Length { .. } => TypeKindTag::Length,
            Encoding::Position2D { .. } => TypeKindTag::Position2D,
            Encoding::Position3D { .. } => TypeKindTag::Position3D,
            Encoding::Displacement2D { .. } => TypeKindTag::Displacement2D,
            Encoding::Direction2D(_) => TypeKindTag::Direction2D,
            Encoding::Direction3D(_) => TypeKindTag::Direction3D,
            Encoding::Rotation2D { .. } => TypeKindTag::Rotation2D,
            Encoding::Frequency(_) => TypeKindTag::Frequency,
            Encoding::Size2D { .. } => TypeKindTag::Size2D,
            Encoding::ImageSize(_) => TypeKindTag::ImageSize,
            Encoding::TimePoint(_) => TypeKindTag::TimePoint,
            Encoding::Duration(_) => TypeKindTag::Duration,
            Encoding::Date => TypeKindTag::Date,
            Encoding::Depth(_) => TypeKindTag::Depth,
            Encoding::RelativeDepth(_) => TypeKindTag::RelativeDepth,
            Encoding::Vector2(_) => TypeKindTag::Vector2,
            Encoding::Vector3(_) => TypeKindTag::Vector3,
            Encoding::Vector4(_) => TypeKindTag::Vector4,
            Encoding::IntVector2(_) => TypeKindTag::IntVector2,
            Encoding::IntVector3(_) => TypeKindTag::IntVector3,
            Encoding::IntVector4(_) => TypeKindTag::IntVector4,
            Encoding::Matrix3(_) => TypeKindTag::Matrix3,
            Encoding::Matrix4(_) => TypeKindTag::Matrix4,
        }
    }
}

impl Narrowing {
    /// How narrowing an integer to 32 bits treats a value that doesn't fit,
    /// decided by the role its slot plays.
    pub fn for_role(role: Option<&Role>) -> Narrowing {
        match role {
            Some(Role::FrameIndex) => Narrowing::Wrap,
            Some(Role::Seed) => Narrowing::Fold,
            _ => Narrowing::Clamp,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::OptionId;

    #[test]
    fn an_encoding_stores_its_own_kind_only() {
        assert!(Encoding::Number(FloatWidth::F32).stores(&TypeKind::Number));
        assert!(!Encoding::Number(FloatWidth::F32).stores(&TypeKind::Integer));
        let options = vec![OptionId::new("fast").unwrap()];
        assert!(Encoding::Enum.stores(&TypeKind::Enum { options }));
        let color = Encoding::Color {
            width: FloatWidth::F16,
            space: ColorSpace::LinearSrgb,
        };
        assert!(!color.stores(&TypeKind::SdrColor));
    }

    /// A counter wraps, a seed folds, the rest clamps.
    #[test]
    fn narrowing_depends_on_the_role() {
        assert_eq!(
            Narrowing::for_role(Some(&Role::FrameIndex)),
            Narrowing::Wrap
        );
        assert_eq!(Narrowing::for_role(Some(&Role::Seed)), Narrowing::Fold);
        assert_eq!(
            Narrowing::for_role(Some(&Role::Intensity)),
            Narrowing::Clamp
        );
        assert_eq!(Narrowing::for_role(None), Narrowing::Clamp);
    }
}
