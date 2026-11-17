use crate::{OptionId, SlotId};
use serde::{Deserialize, Serialize};
use utils::{Result, user_error};

/// What a slot holds: a kind, a shape, and the three wrappers as flags so
/// they never nest. Built through [`SlotType::new`], which refuses the few
/// combinations the fields alone allow, so every `SlotType` is valid.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "SlotTypeFields", into = "SlotTypeFields")]
pub struct SlotType {
    kind: TypeKind,
    shape: Shape,
    with_alpha: bool,
    maybe_infinite: bool,
    optional: bool,
}

/// A slot's meaning, regardless of how many values it holds (its shape) or
/// how they are stored (its encoding).
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum TypeKind {
    Number,
    Integer,
    /// A number in [0, 1].
    Normalized,
    /// A number in [-1, 1].
    SignedNormalized,
    Bool,
    Text,
    RichText,
    Path,
    Enum {
        options: Vec<OptionId>,
    },
    Event,
    /// A colour in [0, 1].
    SdrColor,
    /// A colour of any range.
    Color,
    Angle,
    /// A position in a cycle, in [0, 1).
    Phase,
    Length,
    Position2D,
    Position3D,
    Displacement2D,
    Direction2D,
    Direction3D,
    Rotation2D,
    Frequency,
    /// A continuous extent, >= 0 on each axis.
    Size2D,
    /// An extent in whole texels, >= 1 on each axis.
    ImageSize,
    TimePoint,
    Duration,
    Date,
    Depth,
    RelativeDepth,
    /// A vector whose meaning is unknown, such as a reflected shader uniform.
    Vector2,
    Vector3,
    Vector4,
    IntVector2,
    IntVector3,
    IntVector4,
    Matrix3,
    Matrix4,
    Bundle(Bundle),
}

/// How many values a slot holds, laid out how.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum Shape {
    Single,
    Buffer,
    Image,
    Volume,
}

/// Named members produced and requested together.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Bundle {
    pub members: Vec<Member>,
    /// Whether the shaped members share one extent (one length, one size), as
    /// a Table's columns or a material map's images do.
    pub shared_extent: bool,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Member {
    pub id: SlotId,
    pub slot_type: SlotType,
}

impl SlotType {
    pub fn new(
        kind: TypeKind,
        shape: Shape,
        with_alpha: bool,
        maybe_infinite: bool,
        optional: bool,
    ) -> Result<Self> {
        let is_bundle = matches!(kind, TypeKind::Bundle(_));
        if is_bundle && shape != Shape::Single {
            return Err(user_error!(
                "a {shape:?} of a Bundle: a Bundle of shaped members is the way to shape one"
            ));
        }
        if is_bundle && (with_alpha || maybe_infinite) {
            return Err(user_error!(
                "a Bundle has no alpha and no infinity of its own: its members do"
            ));
        }
        if maybe_infinite && !kind.is_numeric() {
            return Err(user_error!("{kind:?} cannot be infinite"));
        }
        Ok(Self {
            kind,
            shape,
            with_alpha,
            maybe_infinite,
            optional,
        })
    }

    /// One value of `kind`, with no wrapper.
    pub fn single(kind: TypeKind) -> Self {
        Self {
            kind,
            shape: Shape::Single,
            with_alpha: false,
            maybe_infinite: false,
            optional: false,
        }
    }

    /// An image of `kind`. Errors for a Bundle, which has no shape of its own.
    pub fn image(kind: TypeKind) -> Result<Self> {
        Self::new(kind, Shape::Image, false, false, false)
    }

    pub fn with_alpha(self) -> Result<Self> {
        Self::new(
            self.kind,
            self.shape,
            true,
            self.maybe_infinite,
            self.optional,
        )
    }

    pub fn maybe_infinite(self) -> Result<Self> {
        Self::new(self.kind, self.shape, self.with_alpha, true, self.optional)
    }

    pub fn optional(self) -> Self {
        Self {
            optional: true,
            ..self
        }
    }

    pub fn kind(&self) -> &TypeKind {
        &self.kind
    }

    pub fn shape(&self) -> Shape {
        self.shape
    }

    pub fn has_alpha(&self) -> bool {
        self.with_alpha
    }

    pub fn is_maybe_infinite(&self) -> bool {
        self.maybe_infinite
    }

    pub fn is_optional(&self) -> bool {
        self.optional
    }

    /// Every value of `self` is a valid value of `other`, with one sensible
    /// conversion, so the user graph plugs it without asking. The compiled
    /// graph still spells the conversion out.
    pub fn is_subtype_of(&self, other: &SlotType) -> bool {
        let shape_fits = self.shape == other.shape
            || (self.shape == Shape::Single && other.shape == Shape::Image);
        shape_fits
            && (!self.optional || other.optional)
            && (!self.with_alpha || other.with_alpha)
            && (!self.maybe_infinite || other.maybe_infinite)
            && self.kind.is_subkind_of(&other.kind)
    }
}

impl TypeKind {
    pub fn is_numeric(&self) -> bool {
        matches!(
            self,
            TypeKind::Number
                | TypeKind::Integer
                | TypeKind::Normalized
                | TypeKind::SignedNormalized
                | TypeKind::Angle
                | TypeKind::Phase
                | TypeKind::Length
                | TypeKind::Frequency
                | TypeKind::TimePoint
                | TypeKind::Duration
                | TypeKind::Depth
                | TypeKind::RelativeDepth
        )
    }

    /// `self` is `other`, or reaches it through the direct subtype relations
    /// ([`Self::direct_supertypes`]).
    pub fn is_subkind_of(&self, other: &TypeKind) -> bool {
        self == other
            || self
                .direct_supertypes()
                .iter()
                .any(|supertype| supertype.is_subkind_of(other))
    }

    /// The kinds `self` converts into with a single sensible reading: a value
    /// kept (`Integer` into `Number`), a greyscale read as grey (`Normalized`
    /// into `SdrColor`), a meaningful vector read as a generic one.
    fn direct_supertypes(&self) -> Vec<TypeKind> {
        match self {
            TypeKind::Integer => vec![TypeKind::Number],
            TypeKind::Normalized => vec![TypeKind::SdrColor],
            TypeKind::Number => vec![TypeKind::Color],
            TypeKind::SdrColor => vec![TypeKind::Color],
            TypeKind::Text => vec![TypeKind::RichText],
            TypeKind::ImageSize => vec![TypeKind::Size2D, TypeKind::IntVector2],
            TypeKind::Position2D
            | TypeKind::Displacement2D
            | TypeKind::Direction2D
            | TypeKind::Size2D => {
                vec![TypeKind::Vector2]
            }
            TypeKind::Position3D | TypeKind::Direction3D => vec![TypeKind::Vector3],
            TypeKind::IntVector2 => vec![TypeKind::Vector2],
            TypeKind::IntVector3 => vec![TypeKind::Vector3],
            TypeKind::IntVector4 => vec![TypeKind::Vector4],
            TypeKind::SignedNormalized
            | TypeKind::Bool
            | TypeKind::RichText
            | TypeKind::Path
            | TypeKind::Enum { .. }
            | TypeKind::Event
            | TypeKind::Color
            | TypeKind::Angle
            | TypeKind::Phase
            | TypeKind::Length
            | TypeKind::Rotation2D
            | TypeKind::Frequency
            | TypeKind::TimePoint
            | TypeKind::Duration
            | TypeKind::Date
            | TypeKind::Depth
            | TypeKind::RelativeDepth
            | TypeKind::Vector2
            | TypeKind::Vector3
            | TypeKind::Vector4
            | TypeKind::Matrix3
            | TypeKind::Matrix4
            | TypeKind::Bundle(_) => vec![],
        }
    }
}

/// The serialized form, checked by [`SlotType::new`] when read.
#[derive(Serialize, Deserialize)]
struct SlotTypeFields {
    kind: TypeKind,
    #[serde(default = "single")]
    shape: Shape,
    #[serde(default)]
    with_alpha: bool,
    #[serde(default)]
    maybe_infinite: bool,
    #[serde(default)]
    optional: bool,
}

fn single() -> Shape {
    Shape::Single
}

impl TryFrom<SlotTypeFields> for SlotType {
    type Error = utils::Error;
    fn try_from(fields: SlotTypeFields) -> Result<Self> {
        SlotType::new(
            fields.kind,
            fields.shape,
            fields.with_alpha,
            fields.maybe_infinite,
            fields.optional,
        )
    }
}

impl From<SlotType> for SlotTypeFields {
    fn from(slot_type: SlotType) -> Self {
        Self {
            kind: slot_type.kind,
            shape: slot_type.shape,
            with_alpha: slot_type.with_alpha,
            maybe_infinite: slot_type.maybe_infinite,
            optional: slot_type.optional,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle() -> TypeKind {
        TypeKind::Bundle(Bundle {
            members: vec![Member {
                id: SlotId::new("depth").unwrap(),
                slot_type: SlotType::single(TypeKind::Depth),
            }],
            shared_extent: false,
        })
    }

    #[test]
    fn a_shape_never_contains_a_bundle() {
        assert!(SlotType::image(bundle()).is_err());
        assert!(SlotType::new(bundle(), Shape::Buffer, false, false, false).is_err());
        assert!(SlotType::new(bundle(), Shape::Single, false, false, true).is_ok());
    }

    #[test]
    fn a_bundle_has_no_alpha_or_infinity_of_its_own() {
        assert!(SlotType::single(bundle()).with_alpha().is_err());
        assert!(SlotType::single(bundle()).maybe_infinite().is_err());
    }

    #[test]
    fn only_numeric_kinds_can_be_infinite() {
        assert!(SlotType::single(TypeKind::Integer).maybe_infinite().is_ok());
        assert!(
            SlotType::single(TypeKind::Duration)
                .maybe_infinite()
                .is_ok()
        );
        assert!(SlotType::single(TypeKind::Text).maybe_infinite().is_err());
    }

    /// The subtype relations, transitive ones included.
    #[test]
    fn subkinds_follow_the_single_sensible_conversions() {
        let subkind = |kind: TypeKind, of: TypeKind| kind.is_subkind_of(&of);
        assert!(subkind(TypeKind::Integer, TypeKind::Number));
        assert!(subkind(TypeKind::SdrColor, TypeKind::Color));
        assert!(subkind(TypeKind::Normalized, TypeKind::SdrColor));
        assert!(subkind(TypeKind::Normalized, TypeKind::Color));
        assert!(subkind(TypeKind::Number, TypeKind::Color));
        assert!(subkind(TypeKind::ImageSize, TypeKind::Size2D));
        assert!(subkind(TypeKind::ImageSize, TypeKind::Vector2));
        assert!(subkind(TypeKind::Position2D, TypeKind::Vector2));
        assert!(subkind(TypeKind::Text, TypeKind::RichText));
        // Two readings, so a wire policy, never a subtype.
        assert!(!subkind(TypeKind::Normalized, TypeKind::Number));
        assert!(!subkind(TypeKind::Color, TypeKind::SdrColor));
        assert!(!subkind(TypeKind::Vector2, TypeKind::Position2D));
        assert!(!subkind(TypeKind::Number, TypeKind::Integer));
    }

    #[test]
    fn a_wrapper_can_be_added_by_a_subtype_but_never_dropped() {
        let number = SlotType::single(TypeKind::Number);
        assert!(number.is_subtype_of(&number.clone().optional()));
        assert!(!number.clone().optional().is_subtype_of(&number));
        assert!(number.is_subtype_of(&number.clone().with_alpha().unwrap()));
        assert!(!number.clone().with_alpha().unwrap().is_subtype_of(&number));
        assert!(number.is_subtype_of(&number.clone().maybe_infinite().unwrap()));
        assert!(
            !number
                .clone()
                .maybe_infinite()
                .unwrap()
                .is_subtype_of(&number)
        );
    }

    #[test]
    fn a_single_value_is_a_constant_image_but_an_image_is_no_single_value() {
        let color = SlotType::single(TypeKind::Color);
        let image = SlotType::image(TypeKind::Color).unwrap();
        assert!(color.is_subtype_of(&image));
        assert!(!image.is_subtype_of(&color));
        assert!(!color.is_subtype_of(
            &SlotType::new(TypeKind::Color, Shape::Buffer, false, false, false).unwrap()
        ));
    }

    #[test]
    fn a_slot_type_read_from_json_is_checked() {
        let image = serde_json::json!({"kind": "Color", "shape": "Image", "with_alpha": true});
        assert!(serde_json::from_value::<SlotType>(image).is_ok());
        let infinite_text = serde_json::json!({"kind": "Text", "maybe_infinite": true});
        assert!(serde_json::from_value::<SlotType>(infinite_text).is_err());
    }
}
