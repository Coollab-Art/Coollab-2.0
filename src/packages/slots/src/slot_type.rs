use crate::{OptionId, SlotId};
use serde::{Deserialize, Serialize};
use strum::EnumDiscriminants;
use utils::{Result, first_duplicate, user_error};

/// What a slot holds: one kind of value, shaped and wrapped, or a Bundle of
/// named members. See `247-Slot Types.md`.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum SlotType {
    Simple(SimpleType),
    Bundle { bundle: Bundle, optional: bool },
}

/// A kind, a shape, and the wrappers as flags so they never nest. Built
/// through [`SimpleType::new`], which refuses the combinations the fields
/// alone allow, so every `SimpleType` is valid.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "SimpleTypeParts", into = "SimpleTypeParts")]
pub struct SimpleType {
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

/// Named members produced and requested together. It has no shape, alpha
/// or infinity of its own: a Bundle of shaped members is how one is shaped.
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
    /// One value of `kind`, with no wrapper.
    pub fn single(kind: TypeKind) -> Result<Self> {
        SimpleType::single(kind).map(SlotType::Simple)
    }

    /// An image of `kind`.
    pub fn image(kind: TypeKind) -> Result<Self> {
        SimpleType::image(kind).map(SlotType::Simple)
    }

    pub fn bundle(bundle: Bundle) -> Self {
        SlotType::Bundle {
            bundle,
            optional: false,
        }
    }

    pub fn optional(self) -> Self {
        match self {
            SlotType::Simple(simple) => SlotType::Simple(simple.optional()),
            SlotType::Bundle { bundle, .. } => SlotType::Bundle {
                bundle,
                optional: true,
            },
        }
    }

    pub fn is_optional(&self) -> bool {
        match self {
            SlotType::Simple(simple) => simple.wrappers.optional,
            SlotType::Bundle { optional, .. } => *optional,
        }
    }

    /// The simple type, unless this is a Bundle.
    pub fn as_simple(&self) -> Option<&SimpleType> {
        match self {
            SlotType::Simple(simple) => Some(simple),
            SlotType::Bundle { .. } => None,
        }
    }

    /// Every value of `self` is a valid value of `other`, with one sensible
    /// conversion, so the user graph plugs it without asking. The compiled
    /// graph still spells the conversion out. A Bundle is only its own
    /// subtype, until Bundles match by their members.
    pub fn is_subtype_of(&self, other: &SlotType) -> bool {
        match (self, other) {
            (SlotType::Simple(simple), SlotType::Simple(other)) => simple.is_subtype_of(other),
            (
                SlotType::Bundle { bundle, optional },
                SlotType::Bundle {
                    bundle: other,
                    optional: other_optional,
                },
            ) => bundle == other && (!optional || *other_optional),
            (SlotType::Simple(_), SlotType::Bundle { .. })
            | (SlotType::Bundle { .. }, SlotType::Simple(_)) => false,
        }
    }
}

impl SimpleType {
    pub fn new(kind: TypeKind, shape: Shape, wrappers: Wrappers) -> Result<Self> {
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

    /// Errors for an Enum with duplicated or no options.
    pub fn single(kind: TypeKind) -> Result<Self> {
        Self::new(kind, Shape::Single, Wrappers::default())
    }

    pub fn image(kind: TypeKind) -> Result<Self> {
        Self::new(kind, Shape::Image, Wrappers::default())
    }

    pub fn with_alpha(self) -> Self {
        let wrappers = Wrappers {
            with_alpha: true,
            ..self.wrappers
        };
        Self { wrappers, ..self }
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

    pub fn is_subtype_of(&self, other: &SimpleType) -> bool {
        let (wrappers, others) = (self.wrappers, other.wrappers);
        self.shape.fits_into(other.shape)
            && (!wrappers.optional || others.optional)
            && (!wrappers.with_alpha || others.with_alpha)
            && (!wrappers.maybe_infinite || others.maybe_infinite)
            && self.kind.is_subkind_of(&other.kind)
    }
}

impl From<SimpleType> for SlotType {
    fn from(simple: SimpleType) -> Self {
        SlotType::Simple(simple)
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
        if let Some(duplicate) = first_duplicate(members.iter().map(|member| &member.id)) {
            return Err(user_error!(
                "two members of a Bundle have the id `{duplicate}`"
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
    match first_duplicate(options) {
        Some(duplicate) => Err(user_error!("an Enum has the option `{duplicate}` twice")),
        None => Ok(()),
    }
}

impl TypeKind {
    pub fn tag(&self) -> TypeKindTag {
        TypeKindTag::from(self)
    }

    /// The kinds with a [`crate::Domain`], which alone may be infinite.
    pub fn is_numeric(&self) -> bool {
        crate::Domain::of_kind(self).is_some()
    }

    /// `self` is `other`, or reaches it through the direct subkind relations
    /// ([`superkinds`]). No relation involves an Enum, so beyond equality the
    /// tags alone decide.
    pub fn is_subkind_of(&self, other: &TypeKind) -> bool {
        self == other || tag_is_subkind_of(self.tag(), other.tag())
    }
}

fn tag_is_subkind_of(tag: TypeKindTag, other: TypeKindTag) -> bool {
    superkinds(tag)
        .iter()
        .any(|&superkind| superkind == other || tag_is_subkind_of(superkind, other))
}

/// The kinds `tag` converts into with a single sensible reading: a value kept
/// (`Integer` into `Number`), a greyscale read as grey (`Normalized` into
/// `SdrColor`), a meaningful vector read as a generic one.
fn superkinds(tag: TypeKindTag) -> &'static [TypeKindTag] {
    match tag {
        TypeKindTag::Integer => &[TypeKindTag::Number],
        TypeKindTag::Normalized => &[TypeKindTag::SdrColor],
        TypeKindTag::Number | TypeKindTag::SdrColor => &[TypeKindTag::Color],
        TypeKindTag::Text => &[TypeKindTag::RichText],
        TypeKindTag::ImageSize => &[TypeKindTag::Size2D, TypeKindTag::IntVector2],
        TypeKindTag::Position2D
        | TypeKindTag::Displacement2D
        | TypeKindTag::Direction2D
        | TypeKindTag::Size2D
        | TypeKindTag::IntVector2 => &[TypeKindTag::Vector2],
        TypeKindTag::Position3D | TypeKindTag::Direction3D | TypeKindTag::IntVector3 => {
            &[TypeKindTag::Vector3]
        }
        TypeKindTag::IntVector4 => &[TypeKindTag::Vector4],
        TypeKindTag::SignedNormalized
        | TypeKindTag::Bool
        | TypeKindTag::RichText
        | TypeKindTag::Path
        | TypeKindTag::Enum
        | TypeKindTag::Event
        | TypeKindTag::Color
        | TypeKindTag::Angle
        | TypeKindTag::Phase
        | TypeKindTag::Length
        | TypeKindTag::Rotation2D
        | TypeKindTag::Frequency
        | TypeKindTag::TimePoint
        | TypeKindTag::Duration
        | TypeKindTag::Date
        | TypeKindTag::Depth
        | TypeKindTag::RelativeDepth
        | TypeKindTag::Vector2
        | TypeKindTag::Vector3
        | TypeKindTag::Vector4
        | TypeKindTag::Matrix3
        | TypeKindTag::Matrix4 => &[],
    }
}

/// The serialized form, checked by [`SimpleType::new`] when read.
#[derive(Serialize, Deserialize)]
struct SimpleTypeParts {
    kind: TypeKind,
    #[serde(default)]
    shape: Shape,
    #[serde(flatten)]
    wrappers: Wrappers,
}

impl TryFrom<SimpleTypeParts> for SimpleType {
    type Error = utils::Error;
    fn try_from(parts: SimpleTypeParts) -> Result<Self> {
        SimpleType::new(parts.kind, parts.shape, parts.wrappers)
    }
}

impl From<SimpleType> for SimpleTypeParts {
    fn from(simple: SimpleType) -> Self {
        Self {
            kind: simple.kind,
            shape: simple.shape,
            wrappers: simple.wrappers,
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

    fn single(kind: TypeKind) -> SimpleType {
        SimpleType::single(kind).unwrap()
    }

    fn depth_member(id: &str) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type: SlotType::single(TypeKind::Depth).unwrap(),
        }
    }

    #[test]
    fn a_bundle_has_members_with_distinct_ids() {
        assert!(Bundle::new(vec![], false).is_err());
        assert!(Bundle::new(vec![depth_member("depth"), depth_member("depth")], false).is_err());
    }

    #[test]
    fn a_bundle_is_only_its_own_subtype() {
        let bundle = SlotType::bundle(Bundle::new(vec![depth_member("depth")], false).unwrap());
        let other = SlotType::bundle(Bundle::new(vec![depth_member("other")], false).unwrap());
        assert!(bundle.is_subtype_of(&bundle.clone().optional()));
        assert!(!bundle.clone().optional().is_subtype_of(&bundle));
        assert!(!bundle.is_subtype_of(&other));
    }

    #[test]
    fn an_enum_has_distinct_options() {
        let option = || OptionId::new("fast").unwrap();
        assert!(SimpleType::single(TypeKind::Enum { options: vec![] }).is_err());
        assert!(
            SimpleType::single(TypeKind::Enum {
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
        let with_alpha = number.clone().with_alpha();
        let infinite = number.clone().allowing_infinity().unwrap();
        for wrapped in [optional, with_alpha, infinite] {
            assert!(number.is_subtype_of(&wrapped));
            assert!(!wrapped.is_subtype_of(&number));
        }
    }

    #[test]
    fn a_single_value_is_a_constant_image_but_an_image_is_no_single_value() {
        let color = single(TypeKind::Color);
        let image = SimpleType::image(TypeKind::Color).unwrap();
        let buffer = SimpleType::new(TypeKind::Color, Shape::Buffer, Wrappers::default()).unwrap();
        assert!(color.is_subtype_of(&image));
        assert!(!image.is_subtype_of(&color));
        assert!(!color.is_subtype_of(&buffer));
    }

    #[test]
    fn a_simple_type_read_from_json_is_checked() {
        let image = serde_json::json!({"kind": "Color", "shape": "Image", "with_alpha": true});
        assert!(serde_json::from_value::<SimpleType>(image).is_ok());
        let infinite_text = serde_json::json!({"kind": "Text", "maybe_infinite": true});
        assert!(serde_json::from_value::<SimpleType>(infinite_text).is_err());
    }
}
