use crate::{OptionId, SlotId};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use strum::EnumDiscriminants;
use utils::{Result, user_error};

/// What a slot holds: a kind, a shape, and the wrappers as flags so they
/// never nest. Built through [`SlotType::new`], which refuses the few
/// combinations the fields alone allow, so every `SlotType` is valid. See
/// `247-Slot Types.md`.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "SlotTypeParts", into = "SlotTypeParts")]
pub struct SlotType {
    kind: TypeKind,
    shape: Shape,
    wrappers: Wrappers,
}

/// What wraps a slot's kind.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Wrappers {
    pub with_alpha: bool,
    /// Infinity is a value of its own (an infinite repeat count, a clip that
    /// never ends), not one an encoding stores.
    pub maybe_infinite: bool,
    pub optional: bool,
}

/// A slot's meaning, regardless of how many values it holds (its shape) or
/// how they are stored (its encoding). Its tag, [`TypeKindTag`], is what an
/// [`crate::Encoding`] is of.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, EnumDiscriminants)]
#[strum_discriminants(name(TypeKindTag), derive(Hash))]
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
    // The vectors and matrices whose meaning is unknown: what a reflected
    // shader uniform is when nothing says more.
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
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub enum Shape {
    #[default]
    Single,
    Buffer,
    Image,
    Volume,
}

/// Named members produced and requested together. A shape never contains a
/// Bundle: a Bundle of shaped members is how one is shaped.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "BundleParts", into = "BundleParts")]
pub struct Bundle {
    members: Vec<Member>,
    shared_extent: bool,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Member {
    pub id: SlotId,
    pub slot_type: SlotType,
}

impl SlotType {
    pub fn new(kind: TypeKind, shape: Shape, wrappers: Wrappers) -> Result<Self> {
        let is_bundle = matches!(kind, TypeKind::Bundle(_));
        if is_bundle && shape != Shape::Single {
            return Err(
                user_error!("a Bundle cannot be a {shape:?}").fix("shape its members instead")
            );
        }
        if is_bundle && (wrappers.with_alpha || wrappers.maybe_infinite) {
            return Err(
                user_error!("a Bundle has no alpha and no infinity of its own")
                    .fix("put them on its members"),
            );
        }
        if wrappers.maybe_infinite && !kind.is_numeric() {
            return Err(user_error!("{kind:?} cannot be infinite"));
        }
        if let TypeKind::Enum { options } = &kind {
            verify_options(options)?;
        }
        Ok(Self {
            kind,
            shape,
            wrappers,
        })
    }

    /// One value of `kind`, with no wrapper. Errors for an Enum with
    /// duplicated or no options.
    pub fn single(kind: TypeKind) -> Result<Self> {
        Self::new(kind, Shape::Single, Wrappers::default())
    }

    /// An image of `kind`. Errors for a Bundle, which has no shape of its own.
    pub fn image(kind: TypeKind) -> Result<Self> {
        Self::new(kind, Shape::Image, Wrappers::default())
    }

    pub fn with_alpha(self) -> Result<Self> {
        let wrappers = Wrappers {
            with_alpha: true,
            ..self.wrappers
        };
        Self::new(self.kind, self.shape, wrappers)
    }

    pub fn allowing_infinity(self) -> Result<Self> {
        let wrappers = Wrappers {
            maybe_infinite: true,
            ..self.wrappers
        };
        Self::new(self.kind, self.shape, wrappers)
    }

    pub fn optional(self) -> Self {
        let wrappers = Wrappers {
            optional: true,
            ..self.wrappers
        };
        Self { wrappers, ..self }
    }

    pub fn kind(&self) -> &TypeKind {
        &self.kind
    }

    pub fn shape(&self) -> Shape {
        self.shape
    }

    pub fn wrappers(&self) -> Wrappers {
        self.wrappers
    }

    /// Every value of `self` is a valid value of `other`, with one sensible
    /// conversion, so the user graph plugs it without asking. The compiled
    /// graph still spells the conversion out.
    pub fn is_subtype_of(&self, other: &SlotType) -> bool {
        let (wrappers, others) = (self.wrappers, other.wrappers);
        self.shape.fits_into(other.shape)
            && (!wrappers.optional || others.optional)
            && (!wrappers.with_alpha || others.with_alpha)
            && (!wrappers.maybe_infinite || others.maybe_infinite)
            && self.kind.is_subkind_of(&other.kind)
    }
}

impl Shape {
    /// The same shape, or a single value into an image (a constant image).
    pub fn fits_into(self, other: Shape) -> bool {
        self == other || (self == Shape::Single && other == Shape::Image)
    }
}

impl Bundle {
    /// `shared_extent`: the shaped members share one extent (one length, one
    /// size), as a Table's columns or a material map's images do. Errors on
    /// no member, or two with one id.
    pub fn new(members: Vec<Member>, shared_extent: bool) -> Result<Self> {
        if members.is_empty() {
            return Err(user_error!("a Bundle has no member"));
        }
        let mut seen = HashSet::new();
        if let Some(duplicate) = members.iter().find(|member| !seen.insert(&member.id)) {
            return Err(user_error!(
                "two members of a Bundle have the id `{}`",
                duplicate.id
            ));
        }
        Ok(Self {
            members,
            shared_extent,
        })
    }

    pub fn members(&self) -> &[Member] {
        &self.members
    }

    pub fn has_shared_extent(&self) -> bool {
        self.shared_extent
    }
}

fn verify_options(options: &[OptionId]) -> Result<()> {
    if options.is_empty() {
        return Err(user_error!("an Enum has no option"));
    }
    let mut seen = HashSet::new();
    match options.iter().find(|option| !seen.insert(*option)) {
        Some(duplicate) => Err(user_error!("an Enum has the option `{duplicate}` twice")),
        None => Ok(()),
    }
}

impl TypeKind {
    pub fn tag(&self) -> TypeKindTag {
        TypeKindTag::from(self)
    }

    pub fn is_numeric(&self) -> bool {
        match self {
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
            | TypeKind::RelativeDepth => true,
            TypeKind::Bool
            | TypeKind::Text
            | TypeKind::RichText
            | TypeKind::Path
            | TypeKind::Enum { .. }
            | TypeKind::Event
            | TypeKind::SdrColor
            | TypeKind::Color
            | TypeKind::Position2D
            | TypeKind::Position3D
            | TypeKind::Displacement2D
            | TypeKind::Direction2D
            | TypeKind::Direction3D
            | TypeKind::Rotation2D
            | TypeKind::Size2D
            | TypeKind::ImageSize
            | TypeKind::Date
            | TypeKind::Vector2
            | TypeKind::Vector3
            | TypeKind::Vector4
            | TypeKind::IntVector2
            | TypeKind::IntVector3
            | TypeKind::IntVector4
            | TypeKind::Matrix3
            | TypeKind::Matrix4
            | TypeKind::Bundle(_) => false,
        }
    }

    /// `self` is `other`, or reaches it through the direct subkind relations
    /// ([`Self::direct_superkinds`]).
    pub fn is_subkind_of(&self, other: &TypeKind) -> bool {
        self == other
            || self
                .direct_superkinds()
                .iter()
                .any(|superkind| superkind.is_subkind_of(other))
    }

    /// The kinds `self` converts into with a single sensible reading: a value
    /// kept (`Integer` into `Number`), a greyscale read as grey (`Normalized`
    /// into `SdrColor`), a meaningful vector read as a generic one.
    fn direct_superkinds(&self) -> Vec<TypeKind> {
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
struct SlotTypeParts {
    kind: TypeKind,
    #[serde(default)]
    shape: Shape,
    #[serde(flatten)]
    wrappers: Wrappers,
}

impl TryFrom<SlotTypeParts> for SlotType {
    type Error = utils::Error;
    fn try_from(parts: SlotTypeParts) -> Result<Self> {
        SlotType::new(parts.kind, parts.shape, parts.wrappers)
    }
}

impl From<SlotType> for SlotTypeParts {
    fn from(slot_type: SlotType) -> Self {
        Self {
            kind: slot_type.kind,
            shape: slot_type.shape,
            wrappers: slot_type.wrappers,
        }
    }
}

/// The serialized form, checked by [`Bundle::new`] when read.
#[derive(Serialize, Deserialize)]
struct BundleParts {
    members: Vec<Member>,
    #[serde(default)]
    shared_extent: bool,
}

impl TryFrom<BundleParts> for Bundle {
    type Error = utils::Error;
    fn try_from(parts: BundleParts) -> Result<Self> {
        Bundle::new(parts.members, parts.shared_extent)
    }
}

impl From<Bundle> for BundleParts {
    fn from(bundle: Bundle) -> Self {
        Self {
            members: bundle.members,
            shared_extent: bundle.shared_extent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn single(kind: TypeKind) -> SlotType {
        SlotType::single(kind).unwrap()
    }

    fn depth_member(id: &str) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type: single(TypeKind::Depth),
        }
    }

    fn bundle() -> TypeKind {
        TypeKind::Bundle(Bundle::new(vec![depth_member("depth")], false).unwrap())
    }

    #[test]
    fn a_shape_never_contains_a_bundle() {
        assert!(SlotType::image(bundle()).is_err());
        assert!(SlotType::new(bundle(), Shape::Buffer, Wrappers::default()).is_err());
        assert!(single(bundle()).optional().wrappers().optional);
    }

    #[test]
    fn a_bundle_has_no_alpha_or_infinity_of_its_own() {
        assert!(single(bundle()).with_alpha().is_err());
        assert!(single(bundle()).allowing_infinity().is_err());
    }

    #[test]
    fn a_bundle_has_members_with_distinct_ids() {
        assert!(Bundle::new(vec![], false).is_err());
        assert!(Bundle::new(vec![depth_member("depth"), depth_member("depth")], false).is_err());
    }

    #[test]
    fn an_enum_has_distinct_options() {
        let option = || OptionId::new("fast").unwrap();
        assert!(SlotType::single(TypeKind::Enum { options: vec![] }).is_err());
        assert!(
            SlotType::single(TypeKind::Enum {
                options: vec![option(), option()]
            })
            .is_err()
        );
    }

    #[test]
    fn only_numeric_kinds_can_be_infinite() {
        assert!(single(TypeKind::Integer).allowing_infinity().is_ok());
        assert!(single(TypeKind::Duration).allowing_infinity().is_ok());
        assert!(single(TypeKind::Text).allowing_infinity().is_err());
    }

    /// The subkind relations, transitive ones included.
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
        let number = single(TypeKind::Number);
        let optional = number.clone().optional();
        let with_alpha = number.clone().with_alpha().unwrap();
        let infinite = number.clone().allowing_infinity().unwrap();
        for wrapped in [optional, with_alpha, infinite] {
            assert!(number.is_subtype_of(&wrapped));
            assert!(!wrapped.is_subtype_of(&number));
        }
    }

    #[test]
    fn a_single_value_is_a_constant_image_but_an_image_is_no_single_value() {
        let color = single(TypeKind::Color);
        let image = SlotType::image(TypeKind::Color).unwrap();
        let buffer = SlotType::new(TypeKind::Color, Shape::Buffer, Wrappers::default()).unwrap();
        assert!(color.is_subtype_of(&image));
        assert!(!image.is_subtype_of(&color));
        assert!(!color.is_subtype_of(&buffer));
    }

    #[test]
    fn a_slot_type_read_from_json_is_checked() {
        let image = serde_json::json!({"kind": "Color", "shape": "Image", "with_alpha": true});
        assert!(serde_json::from_value::<SlotType>(image).is_ok());
        let infinite_text = serde_json::json!({"kind": "Text", "maybe_infinite": true});
        assert!(serde_json::from_value::<SlotType>(infinite_text).is_err());
    }
}
