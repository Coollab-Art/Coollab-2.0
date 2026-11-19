use crate::{Role, SlotId};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::Range;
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
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Wrappers {
    pub with_alpha: bool,
    /// Infinity is a value of its own (an infinite repeat count, a clip that
    /// never ends), not one an encoding stores.
    pub maybe_infinite: bool,
    pub optional: bool,
}

/// A slot's meaning, regardless of how many values it holds (its shape) or
/// how they are stored (its encoding).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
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
    /// Its options are its slot's: they vary per slot, as a domain does
    /// (`InputSlotContract::options`).
    Enum,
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
    /// How an image is encoded (`Encoding`), as a value.
    ImageEncoding,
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

/// A member of a Bundle: what matching needs of it. Found by its role when
/// it has one, by its id otherwise.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Member {
    pub id: SlotId,
    pub slot_type: SlotType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
}

/// What looking for a member found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemberMatch<'a> {
    Found(&'a Member),
    Missing,
    /// Several members play the role: none matches, not even one with the
    /// id asked.
    Ambiguous,
}

impl SlotType {
    /// What an image is: a colour with alpha.
    pub const IMAGE: SlotType = SlotType::Simple(SimpleType::IMAGE);

    /// One value of `kind`, with no wrapper.
    pub const fn single(kind: TypeKind) -> Self {
        SlotType::Simple(SimpleType::single(kind))
    }

    /// An image of `kind`.
    pub const fn image(kind: TypeKind) -> Self {
        SlotType::Simple(SimpleType::image(kind))
    }

    pub fn bundle(bundle: Bundle) -> Self {
        SlotType::Bundle {
            bundle,
            optional: false,
        }
    }

    /// The kind of a single value, wrapped or not; `None` for a shaped type
    /// or a Bundle.
    pub fn single_kind(&self) -> Option<&TypeKind> {
        self.as_simple()
            .filter(|simple| simple.shape() == Shape::Single)
            .map(SimpleType::kind)
    }

    /// Of any kind, wrapped or not.
    pub fn is_image(&self) -> bool {
        self.as_simple()
            .is_some_and(|simple| simple.shape() == Shape::Image)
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
    /// graph still spells the conversion out. A Bundle is a subtype of one
    /// whose every member it has, found by role or else by id, each a
    /// subtype of the member it is found for: extra members are ignored. One
    /// whose members share an extent takes only a Bundle promising it too.
    pub fn is_subtype_of(&self, other: &SlotType) -> bool {
        match (self, other) {
            (SlotType::Simple(simple), SlotType::Simple(other)) => simple.is_subtype_of(other),
            (
                SlotType::Bundle { bundle, optional },
                SlotType::Bundle {
                    bundle: other,
                    optional: other_optional,
                },
            ) => {
                (!optional || *other_optional)
                    && (!other.shared_extent || bundle.shared_extent)
                    && other
                        .members
                        .iter()
                        .all(|wanted| match bundle.find(wanted) {
                            MemberMatch::Found(member) => {
                                member.slot_type.is_subtype_of(&wanted.slot_type)
                            }
                            MemberMatch::Missing | MemberMatch::Ambiguous => false,
                        })
            }
            (SlotType::Simple(_), SlotType::Bundle { .. })
            | (SlotType::Bundle { .. }, SlotType::Simple(_)) => false,
        }
    }

    /// Its simple parts with their paths, members in order, depth first:
    /// itself when simple. What a Bundle is flattened into once compiled,
    /// where it exists no more. A part of an optional Bundle is optional.
    pub fn leaves(&self) -> Vec<(MemberPath, SimpleType)> {
        let mut leaves = Vec::new();
        self.push_leaves(&MemberPath::root(), false, &mut leaves);
        leaves
    }

    fn push_leaves(
        &self,
        path: &MemberPath,
        in_optional: bool,
        leaves: &mut Vec<(MemberPath, SimpleType)>,
    ) {
        match self {
            SlotType::Simple(simple) => {
                let simple = if in_optional {
                    simple.clone().optional()
                } else {
                    simple.clone()
                };
                leaves.push((path.clone(), simple));
            }
            SlotType::Bundle { bundle, optional } => {
                for member in &bundle.members {
                    member.slot_type.push_leaves(
                        &path.then(&member.id),
                        in_optional || *optional,
                        leaves,
                    );
                }
            }
        }
    }

    /// How many simple parts [`Self::leaves`] gives: 1 for a simple type.
    pub fn leaf_count(&self) -> usize {
        match self {
            SlotType::Simple(_) => 1,
            SlotType::Bundle { bundle, .. } => bundle
                .members
                .iter()
                .map(|member| member.slot_type.leaf_count())
                .sum(),
        }
    }

    /// For each of `wanted`'s leaves, the index among `self`'s leaves of the
    /// one standing for it: its members found as [`Self::is_subtype_of`]
    /// finds them, by role or else by id, at every depth. `None` when a
    /// member is missing or ambiguous, a simple type meets a Bundle, or
    /// `wanted` shares an extent where `self` does not. The leaves' own types
    /// are not compared. The one structural match a Bundle is read through.
    pub fn leaves_standing_for(&self, wanted: &SlotType) -> Option<Vec<usize>> {
        let mut indices = Vec::new();
        self.push_leaves_standing_for(wanted, 0, &mut indices)?;
        Some(indices)
    }

    fn push_leaves_standing_for(
        &self,
        wanted: &SlotType,
        first_leaf: usize,
        indices: &mut Vec<usize>,
    ) -> Option<()> {
        match (self, wanted) {
            (SlotType::Simple(_), SlotType::Simple(_)) => {
                indices.push(first_leaf);
                Some(())
            }
            (SlotType::Bundle { bundle, .. }, SlotType::Bundle { bundle: wanted, .. }) => {
                if wanted.shared_extent && !bundle.shared_extent {
                    return None;
                }
                for wanted_member in &wanted.members {
                    let MemberMatch::Found(found) = bundle.find(wanted_member) else {
                        return None;
                    };
                    let range = bundle.leaf_range(&found.id)?;
                    found.slot_type.push_leaves_standing_for(
                        &wanted_member.slot_type,
                        first_leaf + range.start,
                        indices,
                    )?;
                }
                Some(())
            }
            (SlotType::Simple(_), SlotType::Bundle { .. })
            | (SlotType::Bundle { .. }, SlotType::Simple(_)) => None,
        }
    }
}

/// Where a simple part of a slot sits in it: the ids of the Bundle members
/// leading to it, outermost first. Empty for a simple slot itself.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct MemberPath(Vec<SlotId>);

impl MemberPath {
    /// The slot itself.
    pub fn root() -> Self {
        Self::default()
    }

    /// `self`, then `member`.
    pub fn then(&self, member: &SlotId) -> Self {
        let mut ids = self.0.clone();
        ids.push(member.clone());
        Self(ids)
    }

    /// `self`, then `rest`.
    pub fn joined(&self, rest: &MemberPath) -> Self {
        let mut ids = self.0.clone();
        ids.extend_from_slice(&rest.0);
        Self(ids)
    }

    /// Its outermost member, and the path from there; `None` for the root.
    pub fn split_first(&self) -> Option<(&SlotId, MemberPath)> {
        let (first, rest) = self.0.split_first()?;
        Some((first, Self(rest.to_vec())))
    }

    /// Outermost first.
    pub fn ids(&self) -> &[SlotId] {
        &self.0
    }

    pub fn is_root(&self) -> bool {
        self.0.is_empty()
    }
}

/// `mesh.vertices.position`; empty for the slot itself.
impl fmt::Display for MemberPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<&str> = self.0.iter().map(SlotId::as_str).collect();
        formatter.write_str(&ids.join("."))
    }
}

impl Wrappers {
    pub const NONE: Wrappers = Wrappers {
        with_alpha: false,
        maybe_infinite: false,
        optional: false,
    };
}

impl Default for Wrappers {
    fn default() -> Self {
        Wrappers::NONE
    }
}

/// For a user: `optional Image<Color with alpha>`.
impl fmt::Display for SlotType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (optional, described) = match self {
            SlotType::Simple(simple) => {
                let wrappers = simple.wrappers();
                let mut element = format!("{:?}", simple.kind());
                if wrappers.with_alpha {
                    element += " with alpha";
                }
                if wrappers.maybe_infinite {
                    element += " or infinity";
                }
                let described = match simple.shape() {
                    Shape::Single => element,
                    shape => format!("{shape:?}<{element}>"),
                };
                (wrappers.optional, described)
            }
            SlotType::Bundle { bundle, optional } => {
                let members: Vec<&str> = bundle
                    .members()
                    .iter()
                    .map(|member| member.id.as_str())
                    .collect();
                (*optional, format!("Bundle{{{}}}", members.join(", ")))
            }
        };
        if optional {
            write!(formatter, "optional {described}")
        } else {
            formatter.write_str(&described)
        }
    }
}

impl SimpleType {
    /// What an image is: a colour with alpha.
    pub const IMAGE: SimpleType = SimpleType::image(TypeKind::Color).with_alpha();

    pub fn new(kind: TypeKind, shape: Shape, wrappers: Wrappers) -> Result<Self> {
        if wrappers.maybe_infinite && !kind.is_numeric() {
            return Err(user_error!("{kind:?} cannot be infinite"));
        }
        Ok(Self {
            kind,
            shape,
            wrappers,
        })
    }

    pub const fn single(kind: TypeKind) -> Self {
        Self::shaped(kind, Shape::Single)
    }

    pub const fn image(kind: TypeKind) -> Self {
        Self::shaped(kind, Shape::Image)
    }

    /// `kind` in `shape`, with no wrapper: always valid, since only infinity
    /// is refused to some kinds.
    pub const fn shaped(kind: TypeKind, shape: Shape) -> Self {
        Self {
            kind,
            shape,
            wrappers: Wrappers::NONE,
        }
    }

    pub const fn with_alpha(self) -> Self {
        Self {
            wrappers: Wrappers {
                with_alpha: true,
                maybe_infinite: self.wrappers.maybe_infinite,
                optional: self.wrappers.optional,
            },
            ..self
        }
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
    /// size), as a Table's columns or a material map's images do, so they
    /// share one shape; its single members apply to the whole Bundle. Errors
    /// on no member, two with one id, two playing one archetype part, or
    /// shaped members of several shapes sharing an extent.
    pub fn new(members: Vec<Member>, shared_extent: bool) -> Result<Self> {
        if members.is_empty() {
            return Err(user_error!("a Bundle has no member"));
        }
        if let Some(duplicate) = first_duplicate(members.iter().map(|member| &member.id)) {
            return Err(user_error!(
                "two members of a Bundle have the id `{duplicate}`"
            ));
        }
        let archetype_parts = members.iter().filter_map(|member| match &member.role {
            Some(Role::Archetype(part)) => Some(part),
            _ => None,
        });
        if let Some(part) = first_duplicate(archetype_parts) {
            return Err(user_error!("two members of a Bundle play {part}"));
        }
        if shared_extent {
            let mut shapes = members
                .iter()
                .filter_map(|member| member.slot_type.as_simple())
                .map(SimpleType::shape)
                .filter(|shape| *shape != Shape::Single);
            if let Some(first) = shapes.next()
                && shapes.any(|shape| shape != first)
            {
                return Err(user_error!(
                    "the members of a Bundle sharing one extent have several shapes"
                ));
            }
        }
        Ok(Self {
            members,
            shared_extent,
        })
    }

    /// A Table: `columns`, buffers sharing one length, and `table_wide`
    /// members that apply to the whole Table (a sample rate). Errors on a
    /// column that is not a buffer, or a table-wide member that is not a
    /// single value.
    pub fn table(columns: Vec<Member>, table_wide: Vec<Member>) -> Result<Self> {
        if let Some(column) = columns.iter().find(|column| !is_column(&column.slot_type)) {
            return Err(user_error!(
                "the column `{}` of a Table is not a buffer",
                column.id
            ));
        }
        if let Some(value) = table_wide
            .iter()
            .find(|value| value.slot_type.single_kind().is_none())
        {
            return Err(user_error!(
                "`{}`, a value of a whole Table, is not a single value",
                value.id
            ));
        }
        Bundle::new(columns.into_iter().chain(table_wide).collect(), true)
    }

    /// Members `BundleContract::new` already verified through [`Self::new`].
    pub(crate) fn from_verified_members(members: Vec<Member>, shared_extent: bool) -> Self {
        Self {
            members,
            shared_extent,
        }
    }

    pub fn members(&self) -> &[Member] {
        &self.members
    }

    /// Its buffer members: a Table's columns.
    pub fn columns(&self) -> impl Iterator<Item = &Member> {
        self.members
            .iter()
            .filter(|member| is_column(&member.slot_type))
    }

    /// Where the leaves of the member `id` sit among the Bundle's own
    /// (`SlotType::leaves`); `None` when it has no such member.
    pub fn leaf_range(&self, id: &SlotId) -> Option<Range<usize>> {
        let mut start = 0;
        for member in &self.members {
            let count = member.slot_type.leaf_count();
            if &member.id == id {
                return Some(start..start + count);
            }
            start += count;
        }
        None
    }

    /// The member standing for `wanted`: the one playing its role when it
    /// has one, else the one with its id.
    pub fn find(&self, wanted: &Member) -> MemberMatch<'_> {
        if let Some(role) = &wanted.role {
            let mut playing = self
                .members
                .iter()
                .filter(|member| member.role.as_ref() == Some(role));
            match (playing.next(), playing.next()) {
                (Some(member), None) => return MemberMatch::Found(member),
                (Some(_), Some(_)) => return MemberMatch::Ambiguous,
                (None, _) => {}
            }
        }
        match self.members.iter().find(|member| member.id == wanted.id) {
            Some(member) => MemberMatch::Found(member),
            None => MemberMatch::Missing,
        }
    }

    pub fn has_shared_extent(&self) -> bool {
        self.shared_extent
    }
}

/// A buffer, wrapped or not.
fn is_column(slot_type: &SlotType) -> bool {
    slot_type
        .as_simple()
        .is_some_and(|simple| simple.shape() == Shape::Buffer)
}

impl TypeKind {
    /// The kinds with a [`crate::Domain`], which alone may be infinite.
    pub fn is_numeric(&self) -> bool {
        crate::Domain::of_kind(self).is_some()
    }

    /// `self` is `other`, or reaches it through the direct subkind relations
    /// ([`superkinds`]).
    pub fn is_subkind_of(&self, other: &TypeKind) -> bool {
        self == other
            || superkinds(*self)
                .iter()
                .any(|superkind| superkind.is_subkind_of(other))
    }
}

/// The kinds `kind` converts into with a single sensible reading: a value kept
/// (`Integer` into `Number`), a greyscale read as grey (`Normalized` into
/// `SdrColor`), a meaningful vector read as a generic one.
fn superkinds(kind: TypeKind) -> &'static [TypeKind] {
    match kind {
        TypeKind::Integer => &[TypeKind::Number],
        TypeKind::Normalized => &[TypeKind::SdrColor],
        TypeKind::Number | TypeKind::SdrColor => &[TypeKind::Color],
        TypeKind::Text => &[TypeKind::RichText],
        TypeKind::ImageSize => &[TypeKind::Size2D, TypeKind::IntVector2],
        TypeKind::Position2D
        | TypeKind::Displacement2D
        | TypeKind::Direction2D
        | TypeKind::Size2D
        | TypeKind::IntVector2 => &[TypeKind::Vector2],
        TypeKind::Position3D | TypeKind::Direction3D | TypeKind::IntVector3 => &[TypeKind::Vector3],
        TypeKind::IntVector4 => &[TypeKind::Vector4],
        TypeKind::SignedNormalized
        | TypeKind::Bool
        | TypeKind::RichText
        | TypeKind::Path
        | TypeKind::Enum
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
        | TypeKind::ImageEncoding
        | TypeKind::Vector2
        | TypeKind::Vector3
        | TypeKind::Vector4
        | TypeKind::Matrix3
        | TypeKind::Matrix4 => &[],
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
    use crate::{ArchetypePart, ElementRole};

    fn single(kind: TypeKind) -> SimpleType {
        SimpleType::single(kind)
    }

    fn member(id: &str, slot_type: SlotType, role: Option<Role>) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type,
            role,
        }
    }

    fn depth_member(id: &str) -> Member {
        member(id, SlotType::single(TypeKind::Depth), None)
    }

    fn column(id: &str, kind: TypeKind, role: Option<Role>) -> Member {
        let buffer = SimpleType::new(kind, Shape::Buffer, Wrappers::default()).unwrap();
        member(id, SlotType::Simple(buffer), role)
    }

    fn position() -> Option<Role> {
        Some(Role::Element(ElementRole::Position))
    }

    fn table(columns: Vec<Member>, table_wide: Vec<Member>) -> Result<SlotType> {
        Bundle::table(columns, table_wide).map(SlotType::bundle)
    }

    #[test]
    fn a_bundle_has_members_with_distinct_ids() {
        assert!(Bundle::new(vec![], false).is_err());
        assert!(Bundle::new(vec![depth_member("depth"), depth_member("depth")], false).is_err());
    }

    #[test]
    fn a_bundle_without_a_member_it_is_asked_is_no_subtype() {
        let bundle = SlotType::bundle(Bundle::new(vec![depth_member("depth")], false).unwrap());
        let other = SlotType::bundle(Bundle::new(vec![depth_member("other")], false).unwrap());
        assert!(bundle.is_subtype_of(&bundle.clone().optional()));
        assert!(!bundle.clone().optional().is_subtype_of(&bundle));
        assert!(!bundle.is_subtype_of(&other));
    }

    /// A table with more columns fits a slot asking for fewer, its columns
    /// found by role whatever their ids.
    #[test]
    fn a_bundle_matches_a_superset_of_members_by_role() {
        let particles = table(
            vec![
                column("where", TypeKind::Position2D, position()),
                column(
                    "speed",
                    TypeKind::Displacement2D,
                    Some(Role::Element(ElementRole::Velocity)),
                ),
            ],
            vec![],
        )
        .unwrap();
        let positions = table(
            vec![column("position", TypeKind::Vector2, position())],
            vec![],
        )
        .unwrap();
        assert!(particles.is_subtype_of(&positions));
        assert!(!positions.is_subtype_of(&particles));
    }

    /// Two members playing the role match nothing, even when one has the id
    /// asked.
    #[test]
    fn an_ambiguous_role_matches_nothing() {
        let two_positions = table(
            vec![
                column("a", TypeKind::Position2D, position()),
                column("b", TypeKind::Position2D, position()),
            ],
            vec![],
        )
        .unwrap();
        let positions = table(vec![column("a", TypeKind::Position2D, position())], vec![]).unwrap();
        assert!(!two_positions.is_subtype_of(&positions));
    }

    #[test]
    fn a_nested_bundle_matches_by_its_members() {
        let vertices = |columns| table(columns, vec![]).unwrap();
        let mesh = |vertex_columns| {
            SlotType::bundle(
                Bundle::new(
                    vec![member("vertices", vertices(vertex_columns), None)],
                    false,
                )
                .unwrap(),
            )
        };
        let full = mesh(vec![
            column("position", TypeKind::Position3D, position()),
            column("uv", TypeKind::Vector2, None),
        ]);
        let wanted = mesh(vec![column("position", TypeKind::Position3D, position())]);
        assert!(full.is_subtype_of(&wanted));
        assert!(!wanted.is_subtype_of(&full));
    }

    /// Columns of one length are a promise a Bundle of loose buffers does not
    /// make: it plugs into no Table, though a Table plugs into it.
    #[test]
    fn a_bundle_sharing_an_extent_takes_only_one_sharing_it() {
        let columns = || vec![column("a", TypeKind::Number, None)];
        let shared = table(columns(), vec![]).unwrap();
        let loose = SlotType::bundle(Bundle::new(columns(), false).unwrap());
        assert!(!loose.is_subtype_of(&shared));
        assert!(shared.is_subtype_of(&loose));
        assert_eq!(loose.leaves_standing_for(&shared), None);
        assert_eq!(shared.leaves_standing_for(&loose), Some(vec![0]));
    }

    /// A member's leaves start past those of the members before it, a nested
    /// Bundle counting all of its own.
    #[test]
    fn the_leaves_of_a_member_follow_those_before_it() {
        let pair = SlotType::bundle(
            Bundle::new(vec![image_member("x"), image_member("y")], false).unwrap(),
        );
        let bundle = Bundle::new(
            vec![member("pair", pair, None), image_member("after")],
            false,
        )
        .unwrap();
        assert_eq!(bundle.leaf_range(&SlotId::new("pair").unwrap()), Some(0..2));
        assert_eq!(
            bundle.leaf_range(&SlotId::new("after").unwrap()),
            Some(2..3)
        );
        assert_eq!(bundle.leaf_range(&SlotId::new("missing").unwrap()), None);
    }

    fn image_member(id: &str) -> Member {
        member(id, SlotType::IMAGE, None)
    }

    fn ids(path: &MemberPath) -> Vec<&str> {
        path.ids().iter().map(SlotId::as_str).collect()
    }

    /// A nested Bundle flattens depth first, each part named by its path.
    #[test]
    fn a_nested_bundle_flattens_by_member_path() {
        let vertices = SlotType::bundle(
            Bundle::new(vec![image_member("position"), depth_member("depth")], false).unwrap(),
        );
        let mesh = SlotType::bundle(
            Bundle::new(
                vec![member("vertices", vertices, None), image_member("albedo")],
                false,
            )
            .unwrap(),
        );
        let leaves = mesh.leaves();
        let paths: Vec<Vec<&str>> = leaves.iter().map(|(path, _)| ids(path)).collect();
        assert_eq!(
            paths,
            [
                vec!["vertices", "position"],
                vec!["vertices", "depth"],
                vec!["albedo"]
            ]
        );
        assert_eq!(mesh.leaf_count(), 3);
        assert_eq!(leaves[0].0.to_string(), "vertices.position");
        assert!(SlotType::IMAGE.leaves()[0].0.is_root());
    }

    /// Each leaf asked for is found in the producer, in the order asked,
    /// whatever the producer's order; an extra member is skipped.
    #[test]
    fn the_leaves_standing_for_a_smaller_bundle_are_found_by_member() {
        let produced = SlotType::bundle(
            Bundle::new(
                vec![image_member("a"), image_member("extra"), image_member("b")],
                false,
            )
            .unwrap(),
        );
        let wanted = SlotType::bundle(
            Bundle::new(vec![image_member("b"), image_member("a")], false).unwrap(),
        );
        assert_eq!(produced.leaves_standing_for(&wanted), Some(vec![2, 0]));
        assert_eq!(wanted.leaves_standing_for(&produced), None);
        assert_eq!(produced.leaves_standing_for(&SlotType::IMAGE), None);
    }

    #[test]
    fn a_part_of_an_optional_bundle_is_optional() {
        let bundle = SlotType::bundle(Bundle::new(vec![image_member("a")], false).unwrap());
        assert!(bundle.clone().optional().leaves()[0].1.wrappers().optional);
        assert!(!bundle.leaves()[0].1.wrappers().optional);
    }

    #[test]
    fn two_members_never_play_one_archetype_part() {
        let output = Some(Role::Archetype(ArchetypePart::GeneratorOutput));
        let twice = vec![
            member("a", SlotType::IMAGE, output.clone()),
            member("b", SlotType::IMAGE, output),
        ];
        assert!(Bundle::new(twice, false).is_err());
    }

    #[test]
    fn members_sharing_an_extent_share_a_shape() {
        let image = member("image", SlotType::IMAGE, None);
        let buffer = column("buffer", TypeKind::Number, None);
        assert!(Bundle::new(vec![image.clone(), buffer.clone()], true).is_err());
        assert!(Bundle::new(vec![image, buffer], false).is_ok());
        assert!(table(vec![member("image", SlotType::IMAGE, None)], vec![]).is_err());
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
        let image = SimpleType::image(TypeKind::Color);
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
