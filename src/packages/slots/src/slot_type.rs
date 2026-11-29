use crate::{AlphaEncoding, ElementRole, Encoding, Role, SlotId};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;
use std::ops::Range;
use std::sync::Arc;
use utils::{Result, first_duplicate, unsupported_error, user_error};

/// What a slot holds: one kind of value in a form, wrapped, or a Bundle of
/// named members. See `247-Slot Types.md`.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum SlotType {
    Leaf(LeafType),
    Bundle { bundle: Bundle, optional: bool },
}

/// A kind, a form, and the wrappers as flags so they never nest. Built
/// through [`LeafType::new`], which refuses the combinations the fields
/// alone allow, so every `LeafType` is valid. A function's kind is its
/// output's.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "LeafTypeParts", into = "LeafTypeParts")]
pub struct LeafType {
    kind: ValueType,
    form: Form,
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

/// A slot's meaning, regardless of its form (one value, a function of
/// parameters, a list) or how it is stored (its encoding).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize, strum::EnumIter)]
pub enum ValueType {
    Number,
    Integer,
    /// An index into a `List`: a whole number, never negative.
    Index,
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
    /// Display-referred: 1 is the display's white. It may overshoot
    /// (additive accumulation, a feedback buffer). It differs from `Radiance`
    /// in meaning, not range: `271-Color and Radiance.md`.
    Color,
    /// Scene-referred, unbounded and linear (a renderer's, a camera's,
    /// an HDR file's): 1 is the reference white.
    Radiance,
    Angle,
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

/// What a leaf's values are a function of, never how they are stored: the
/// [`Storage`] runtime pins hold derives from it. See `306-Function Types.md`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Form {
    /// One value.
    Value,
    /// A value for each value of its parameters, in order: an image is a
    /// function of a `Position2D`.
    Function { parameters: Parameters },
    /// A value for each `Index` of a dynamic count.
    List,
}

/// The parameters of a [`Form::Function`]: at least one, each id a valid
/// [`SlotId`] and none repeated, which [`Parameters::new`] checks.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Parameters(Cow<'static, [Parameter]>);

/// A parameter of a [`Form::Function`]: named, of a type.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub struct Parameter {
    /// A string, not a [`SlotId`], so the image and volume parameters can be
    /// constants; checked by [`Parameters::new`].
    pub id: Cow<'static, str>,
    #[serde(rename = "type")]
    pub value_type: ValueType,
}

/// How the runtime stores a leaf's values, derived from its form
/// ([`LeafType::storage`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Storage {
    Value,
    /// A function of a `Position2D`.
    Image,
    /// A function of a `Position3D`.
    Volume,
    /// A `List`.
    Buffer,
}

/// An image's one parameter.
const POSITION_2D: &[Parameter] = &[Parameter {
    id: Cow::Borrowed("position"),
    value_type: ValueType::Position2D,
}];

/// A volume's one parameter.
const POSITION_3D: &[Parameter] = &[Parameter {
    id: Cow::Borrowed("position"),
    value_type: ValueType::Position3D,
}];

/// Named members produced and requested together. It has no form, alpha
/// or infinity of its own: a Bundle of Lists sharing an extent is a Table.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "BundleParts", into = "BundleParts")]
pub struct Bundle {
    /// Shared: a Bundle type is cloned with every pin and HirNode carrying it.
    members: Arc<[Member]>,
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

impl Member {
    /// A member playing `role`, named for it.
    pub fn playing(role: ElementRole, slot_type: SlotType) -> Self {
        Self {
            id: role.slot_id(),
            slot_type,
            role: Some(Role::Element(role)),
        }
    }

    /// A member named `id`, playing the role `id` names ([`Self::role_named_by`]).
    pub fn deducing_role(id: SlotId, slot_type: SlotType) -> Self {
        let role = Self::role_named_by(&id);
        Self {
            id,
            slot_type,
            role,
        }
    }

    /// The role `id` names, which whoever makes a Table deduces a member's
    /// from (a CSV's `position` column): an element role, its British
    /// spelling included.
    pub fn role_named_by(id: &SlotId) -> Option<Role> {
        ElementRole::named(id.as_str()).map(Role::Element)
    }
}

/// What looking for a member found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MemberMatch<'a> {
    Found(&'a Member),
    Missing,
    /// Several members play the role: none matches, not even one with the
    /// id asked.
    Ambiguous,
}

impl SlotType {
    /// `Radiance` with alpha (`LeafType::RADIANCE_IMAGE`).
    pub const RADIANCE_IMAGE: SlotType = SlotType::Leaf(LeafType::RADIANCE_IMAGE);

    /// One value of `kind`, with no wrapper.
    pub const fn single(kind: ValueType) -> Self {
        SlotType::Leaf(LeafType::single(kind))
    }

    /// An image of `kind`.
    pub const fn image(kind: ValueType) -> Self {
        SlotType::Leaf(LeafType::image(kind))
    }

    /// A column of `kind`: a `List` of its values, with no wrapper.
    pub const fn column_of(kind: ValueType) -> Self {
        SlotType::Leaf(LeafType::list(kind))
    }

    /// A column of values stored as `element`: of its kind, with alpha where it has one.
    pub fn column_holding(element: &Encoding) -> Self {
        SlotType::Leaf(LeafType::storing(element, Storage::Buffer))
    }

    pub fn bundle(bundle: impl Into<Bundle>) -> Self {
        SlotType::Bundle {
            bundle: bundle.into(),
            optional: false,
        }
    }

    /// The kind of a single value, wrapped or not; `None` for a function, a
    /// list or a Bundle.
    pub fn single_kind(&self) -> Option<&ValueType> {
        self.as_leaf()
            .filter(|leaf| *leaf.form() == Form::Value)
            .map(LeafType::kind)
    }

    /// The type of a column (a `List`); `None` for any other type.
    pub fn column_type(&self) -> Option<&LeafType> {
        self.as_leaf().filter(|leaf| *leaf.form() == Form::List)
    }

    /// A function of a `Position2D`, of any kind, wrapped or not.
    pub fn is_image(&self) -> bool {
        self.as_leaf().is_some_and(LeafType::is_image)
    }

    /// A single Event, wrapped or not.
    pub fn is_event(&self) -> bool {
        self.single_kind() == Some(&ValueType::Event)
    }

    pub fn optional(self) -> Self {
        self.optional_if(true)
    }

    /// Made optional when `optional`, unchanged otherwise.
    pub fn optional_if(self, optional: bool) -> Self {
        match self {
            SlotType::Leaf(leaf) => SlotType::Leaf(leaf.optional_if(optional)),
            SlotType::Bundle {
                bundle,
                optional: already,
            } => SlotType::Bundle {
                bundle,
                optional: already || optional,
            },
        }
    }

    pub fn is_optional(&self) -> bool {
        match self {
            SlotType::Leaf(leaf) => leaf.wrappers.optional,
            SlotType::Bundle { optional, .. } => *optional,
        }
    }

    /// The leaf type, unless this is a Bundle.
    pub fn as_leaf(&self) -> Option<&LeafType> {
        match self {
            SlotType::Leaf(leaf) => Some(leaf),
            SlotType::Bundle { .. } => None,
        }
    }

    /// Every value of `self` is a valid value of `other`, with one sensible
    /// conversion, so the user graph plugs it without asking. The compiled
    /// graph still spells the conversion out. A Bundle is a subtype of one
    /// whose every member it has, as [`Self::matched_leaves`] finds them,
    /// each a subtype of the member it is found for, and optional only where
    /// that one is: extra members are ignored. One whose members share an
    /// extent takes only a Bundle promising it too.
    pub fn is_subtype_of(&self, other: &SlotType) -> bool {
        self.match_leaves(
            other,
            &|optional, other_optional| !optional || other_optional,
            &mut |leaf| leaf.produced.is_subtype_of(&leaf.wanted),
        )
        .is_some()
    }

    /// Its leaf parts with their paths, members in order, depth first:
    /// itself when a leaf. What a Bundle is flattened into once compiled,
    /// where it exists no more. A part of an optional Bundle is optional.
    pub fn leaves(&self) -> Vec<(MemberPath, LeafType)> {
        let mut leaves = Vec::new();
        for_each_leaf(self, &mut |ids, leaf, in_optional| {
            leaves.push((
                MemberPath::from_ids(ids),
                leaf.clone().optional_if(in_optional),
            ));
        });
        leaves
    }

    /// The type of its member at `path`, itself at the root; `None` when it
    /// has no such member. A member of an optional Bundle is optional.
    pub fn member_type(&self, path: &MemberPath) -> Option<SlotType> {
        let Some((first, rest)) = path.split_first() else {
            return Some(self.clone());
        };
        let SlotType::Bundle { bundle, optional } = self else {
            return None;
        };
        let member = bundle.members().iter().find(|member| &member.id == first)?;
        Some(member.slot_type.member_type(&rest)?.optional_if(*optional))
    }

    /// The types of [`Self::leaves`], without their paths.
    pub fn leaf_types(&self) -> Vec<LeafType> {
        let mut types = Vec::new();
        for_each_leaf(self, &mut |_, leaf, in_optional| {
            types.push(leaf.clone().optional_if(in_optional));
        });
        types
    }

    /// The role each of [`Self::leaves`] plays, in order: a leaf type's is
    /// `own`, the role its slot plays; a member's is the member's own, so a
    /// Bundle's own role reaches none of its parts.
    pub fn leaf_roles(&self, own: Option<&Role>) -> Vec<Option<Role>> {
        match self {
            SlotType::Leaf(_) => vec![own.cloned()],
            SlotType::Bundle { bundle, .. } => bundle
                .members
                .iter()
                .flat_map(|member| member.slot_type.leaf_roles(member.role.as_ref()))
                .collect(),
        }
    }

    /// How many leaf parts [`Self::leaves`] gives: 1 for a leaf type.
    pub fn leaf_count(&self) -> usize {
        match self {
            SlotType::Leaf(_) => 1,
            SlotType::Bundle { bundle, .. } => bundle
                .members
                .iter()
                .map(|member| member.slot_type.leaf_count())
                .sum(),
        }
    }

    /// For each of `wanted`'s leaves, in order, the leaf of `self` standing
    /// for it: its members found by role or else by id, at every depth.
    /// `None` when a member is missing or ambiguous, a leaf type meets a
    /// Bundle, or `wanted` shares an extent where `self` does not. The
    /// leaves' types are not compared. The one structural match a Bundle is
    /// read through.
    pub fn matched_leaves(&self, wanted: &SlotType) -> Option<Vec<MatchedLeaf>> {
        let mut matched = Vec::new();
        self.match_leaves(wanted, &|_, _| true, &mut |leaf| {
            matched.push(leaf);
            true
        })?;
        Some(matched)
    }

    /// Whether what produces `self` feeds a slot of `target` with nothing
    /// to convert: the same type, an image of a subtype, or a Bundle holding
    /// every member `target` asks ([`Self::matched_leaves`]), each plugging
    /// as it is into the member it is found for. Its other members are not
    /// wired.
    // TODO(Slots) the subtype plugs through an explicit conversion op,
    // empty when the bits are the same, once the compiler inserts them;
    // until then an image of any kind is one RGBA texture, which nothing
    // converts.
    pub fn plugs_as_is(&self, target: &SlotType) -> bool {
        match (self, target) {
            (produced, expected)
                if produced.is_image()
                    && expected.is_image()
                    && produced.is_optional() == expected.is_optional() =>
            {
                produced.is_subtype_of(expected)
            }
            (SlotType::Bundle { .. }, SlotType::Bundle { .. }) => {
                self.is_optional() == target.is_optional()
                    && self.matched_leaves(target).is_some_and(|leaves| {
                        leaves.into_iter().all(|leaf| {
                            SlotType::Leaf(leaf.produced).plugs_as_is(&SlotType::Leaf(leaf.wanted))
                        })
                    })
            }
            _ => self == target,
        }
    }

    /// [`Self::matched_leaves`] by path: each of `wanted`'s leaves, in
    /// order, with the leaf of `self` standing for it and that leaf's path.
    pub fn matched_leaf_paths(&self, wanted: &SlotType) -> Option<Vec<MatchedLeafPath>> {
        let matched = self.matched_leaves(wanted)?;
        let produced = self.leaves();
        wanted
            .leaves()
            .into_iter()
            .zip(matched)
            .map(|((wanted, _), matched)| {
                let (produced, _) = produced.get(matched.produced_index)?;
                Some(MatchedLeafPath {
                    wanted,
                    produced: produced.clone(),
                    matched,
                })
            })
            .collect()
    }

    /// Calls `visit` on each leaf [`Self::matched_leaves`] matches, in order;
    /// `None` when it matches none, `optionals_fit` refuses whether a pair -
    /// two Bundles, or two leaves - is optional of its own, or `visit`
    /// refuses a leaf.
    fn match_leaves(
        &self,
        wanted: &SlotType,
        optionals_fit: &impl Fn(bool, bool) -> bool,
        visit: &mut impl FnMut(MatchedLeaf) -> bool,
    ) -> Option<()> {
        self.match_leaves_from(wanted, 0, (false, false), optionals_fit, visit)
    }

    fn match_leaves_from(
        &self,
        wanted: &SlotType,
        first_leaf: usize,
        (in_optional, wanted_in_optional): (bool, bool),
        optionals_fit: &impl Fn(bool, bool) -> bool,
        visit: &mut impl FnMut(MatchedLeaf) -> bool,
    ) -> Option<()> {
        if !optionals_fit(self.is_optional(), wanted.is_optional()) {
            return None;
        }
        match (self, wanted) {
            (SlotType::Leaf(produced), SlotType::Leaf(wanted)) => visit(MatchedLeaf {
                produced_index: first_leaf,
                produced: produced.clone().optional_if(in_optional),
                wanted: wanted.clone().optional_if(wanted_in_optional),
            })
            .then_some(()),
            (
                SlotType::Bundle { bundle, optional },
                SlotType::Bundle {
                    bundle: wanted,
                    optional: wanted_optional,
                },
            ) => {
                if wanted.shared_extent && !bundle.shared_extent {
                    return None;
                }
                let in_optional = (
                    in_optional || *optional,
                    wanted_in_optional || *wanted_optional,
                );
                for wanted_member in wanted.members() {
                    let MemberMatch::Found(found) = bundle.find(wanted_member) else {
                        return None;
                    };
                    let range = bundle.leaf_range(&found.id)?;
                    found.slot_type.match_leaves_from(
                        &wanted_member.slot_type,
                        first_leaf + range.start,
                        in_optional,
                        optionals_fit,
                        visit,
                    )?;
                }
                Some(())
            }
            (SlotType::Leaf(_), SlotType::Bundle { .. })
            | (SlotType::Bundle { .. }, SlotType::Leaf(_)) => None,
        }
    }
}

/// A leaf a slot wants, and the leaf of what feeds it standing for it
/// ([`SlotType::matched_leaves`]), both typed as [`SlotType::leaves`] types
/// them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MatchedLeaf {
    /// Its index among the leaves of what feeds the slot.
    pub produced_index: usize,
    pub produced: LeafType,
    pub wanted: LeafType,
}

/// A leaf a slot wants, and the leaf of what feeds it standing for it, by
/// path ([`SlotType::matched_leaf_paths`]).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct MatchedLeafPath {
    /// Its path in what the slot wants.
    pub wanted: MemberPath,
    /// The path of the leaf standing for it in what feeds the slot.
    pub produced: MemberPath,
    pub matched: MatchedLeaf,
}

/// Where the leaves of each of slots laid one after the other sit among all
/// of theirs, from each one's leaf count: a Bundle's members, a function's
/// parameters, an op's outputs.
pub fn leaf_ranges(
    leaf_counts: impl IntoIterator<Item = usize>,
) -> impl Iterator<Item = Range<usize>> {
    leaf_counts.into_iter().scan(0, |start, count| {
        let range = *start..*start + count;
        *start += count;
        Some(range)
    })
}

/// A slot seen as the tree [`SlotType::leaves`] flattens: a leaf, or
/// a Bundle of members, each a tree of its own. Every flattening goes
/// through [`for_each_leaf`], so their orders agree.
pub(crate) trait SlotTree: Sized {
    type Leaf;
    type Member;
    fn split(&self) -> Split<'_, Self>;
    /// A member's id, and the tree it is.
    fn member(member: &Self::Member) -> (&SlotId, &Self);
}

pub(crate) enum Split<'a, Tree: SlotTree> {
    Leaf(&'a Tree::Leaf),
    Bundle {
        members: &'a [Tree::Member],
        optional: bool,
    },
    /// What a generic input received (`OutputContent::SameAs`): its parts
    /// are known once a placement binds it, so the tree declares none.
    Unbound,
}

impl SlotTree for SlotType {
    type Leaf = LeafType;
    type Member = Member;
    fn split(&self) -> Split<'_, Self> {
        match self {
            SlotType::Leaf(leaf) => Split::Leaf(leaf),
            SlotType::Bundle { bundle, optional } => Split::Bundle {
                members: bundle.members(),
                optional: *optional,
            },
        }
    }
    fn member(member: &Member) -> (&SlotId, &Self) {
        (&member.id, &member.slot_type)
    }
}

/// Calls `visit` on each leaf of `tree`, members in order, depth first, with
/// the ids of the members leading to it, outermost first, and whether it is
/// within an optional Bundle.
pub(crate) fn for_each_leaf<'a, Tree: SlotTree>(
    tree: &'a Tree,
    visit: &mut impl FnMut(&[&'a SlotId], &'a Tree::Leaf, bool),
) {
    walk_leaves(tree, &mut Vec::new(), false, visit);
}

fn walk_leaves<'a, Tree: SlotTree>(
    tree: &'a Tree,
    ids: &mut Vec<&'a SlotId>,
    in_optional: bool,
    visit: &mut impl FnMut(&[&'a SlotId], &'a Tree::Leaf, bool),
) {
    match tree.split() {
        Split::Leaf(leaf) => visit(ids, leaf, in_optional),
        Split::Bundle { members, optional } => {
            for member in members {
                let (id, member) = Tree::member(member);
                ids.push(id);
                walk_leaves(member, ids, in_optional || optional, visit);
                ids.pop();
            }
        }
        Split::Unbound => {}
    }
}

/// Where a leaf part of a slot sits in it: the ids of the Bundle members
/// leading to it, outermost first. Empty for a leaf slot itself.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Default)]
pub struct MemberPath(Vec<SlotId>);

impl MemberPath {
    /// The slot itself.
    pub fn root() -> Self {
        Self::default()
    }

    /// The path through `ids`, outermost first.
    pub(crate) fn from_ids(ids: &[&SlotId]) -> Self {
        Self(ids.iter().map(|&id| id.clone()).collect())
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

    /// `prefix`, then maybe more.
    pub fn starts_with(&self, prefix: &MemberPath) -> bool {
        self.0.starts_with(&prefix.0)
    }
}

/// `mesh.vertices.position`; empty for the slot itself.
impl fmt::Display for MemberPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let ids: Vec<&str> = self.0.iter().map(SlotId::as_str).collect();
        formatter.write_str(&ids.join("."))
    }
}

/// A slot, or a member of it at any depth: what a graph addresses a pin by
/// once a Bundle pin is split into its members' pins. Written
/// `transform.position`, never a slot id: ids hold no `.`.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct SlotPath {
    pub slot: SlotId,
    pub member: MemberPath,
}

impl SlotPath {
    /// The slot itself.
    pub fn of_slot(slot: SlotId) -> Self {
        Self {
            slot,
            member: MemberPath::root(),
        }
    }

    /// `self`, then `member`.
    pub fn then(&self, member: &SlotId) -> Self {
        Self {
            slot: self.slot.clone(),
            member: self.member.then(member),
        }
    }

    /// The Bundle it is a member of; `None` for a slot.
    pub fn parent(&self) -> Option<SlotPath> {
        let (_, outer) = self.member.0.split_last()?;
        Some(Self {
            slot: self.slot.clone(),
            member: MemberPath(outer.to_vec()),
        })
    }

    /// `ancestor`, or one of its members at any depth.
    pub fn is_at_or_within(&self, ancestor: &SlotPath) -> bool {
        self.slot == ancestor.slot && self.member.starts_with(&ancestor.member)
    }

    /// One of `ancestor`'s members at any depth, not `ancestor` itself.
    pub fn is_member_of(&self, ancestor: &SlotPath) -> bool {
        self.is_at_or_within(ancestor) && self != ancestor
    }

    /// What its `Display` writes. Errors on an id breaking the convention.
    pub fn parse(text: &str) -> Result<Self> {
        let mut ids = text.split('.').map(SlotId::new);
        let slot = ids
            .next()
            .unwrap_or_else(|| Err(user_error!("an empty slot path")))?;
        Ok(Self {
            slot,
            member: MemberPath(ids.collect::<Result<_>>()?),
        })
    }
}

impl fmt::Display for SlotPath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.slot.as_str())?;
        for id in &self.member.0 {
            write!(formatter, ".{id}")?;
        }
        Ok(())
    }
}

impl TryFrom<String> for SlotPath {
    type Error = utils::Error;
    fn try_from(text: String) -> Result<Self> {
        Self::parse(&text)
    }
}

impl From<SlotPath> for String {
    fn from(path: SlotPath) -> Self {
        path.to_string()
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

/// For a user: `optional Position 2D -> Color with alpha`, `List<Number>`,
/// `(Color, Color) -> Color`.
impl fmt::Display for SlotType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (optional, described) = match self {
            SlotType::Leaf(leaf) => {
                let wrappers = leaf.wrappers();
                let mut element = leaf.kind().label().to_owned();
                if wrappers.with_alpha {
                    element += " with alpha";
                }
                if wrappers.maybe_infinite {
                    element += " or infinity";
                }
                let described = match leaf.form() {
                    Form::Value => element,
                    Form::List => format!("List<{element}>"),
                    Form::Function { parameters } => {
                        let labels: Vec<&str> = parameters
                            .as_slice()
                            .iter()
                            .map(|parameter| parameter.value_type.label())
                            .collect();
                        match labels[..] {
                            [one] => format!("{one} -> {element}"),
                            _ => format!("({}) -> {element}", labels.join(", ")),
                        }
                    }
                };
                (wrappers.optional, described)
            }
            SlotType::Bundle { bundle, optional } => {
                let members: Vec<&str> = bundle
                    .members()
                    .iter()
                    .map(|member| member.id.as_str())
                    .collect();
                let kind = if bundle.has_shared_extent() {
                    "Table"
                } else {
                    "Bundle"
                };
                // "any Table", not "any Table{}".
                let described = match members[..] {
                    [] => kind.to_owned(),
                    _ => format!("{kind}{{{}}}", members.join(", ")),
                };
                (*optional, described)
            }
        };
        if optional {
            write!(formatter, "optional {described}")
        } else {
            formatter.write_str(&described)
        }
    }
}

impl LeafType {
    /// `Radiance` with alpha, the widest colour kind, which every colour
    /// image is a subtype of: what an image of any colour is declared until
    /// a placement binds it.
    pub const RADIANCE_IMAGE: LeafType =
        LeafType::stored_with_alpha(ValueType::Radiance, Storage::Image);
    /// `Color`s with alpha: what an ISF reads and shows.
    pub const COLOR_IMAGE: LeafType = LeafType::stored_with_alpha(ValueType::Color, Storage::Image);

    /// Errors on an infinite kind that is not numeric.
    pub fn new(kind: ValueType, form: Form, wrappers: Wrappers) -> Result<Self> {
        if wrappers.maybe_infinite && !kind.is_numeric() {
            return Err(user_error!("{kind:?} cannot be infinite"));
        }
        Ok(Self {
            kind,
            form,
            wrappers,
        })
    }

    pub const fn single(kind: ValueType) -> Self {
        Self::stored(kind, Storage::Value)
    }

    /// A function of a `Position2D` giving `kind`.
    pub const fn image(kind: ValueType) -> Self {
        Self::stored(kind, Storage::Image)
    }

    /// [`Self::stored`] with alpha, for a constant: `with_alpha` cannot be a
    /// const fn, a `LeafType` having drop glue (a function's parameters).
    pub const fn stored_with_alpha(kind: ValueType, storage: Storage) -> Self {
        Self {
            kind,
            form: Form::of_storage(storage),
            wrappers: Wrappers {
                with_alpha: true,
                ..Wrappers::NONE
            },
        }
    }

    /// A `List` of `kind`.
    pub const fn list(kind: ValueType) -> Self {
        Self::stored(kind, Storage::Buffer)
    }

    /// `kind` in the form `storage` stores, with no wrapper: always valid,
    /// since only infinity is refused to some kinds.
    pub const fn stored(kind: ValueType, storage: Storage) -> Self {
        Self {
            kind,
            form: Form::of_storage(storage),
            wrappers: Wrappers::NONE,
        }
    }

    /// Values of the kind `encoding` stores, as `storage` stores them, with
    /// alpha where it stores one: the type whose values it holds exactly.
    pub fn storing(encoding: &Encoding, storage: Storage) -> Self {
        let leaf = Self::stored(encoding.kind(), storage);
        if encoding.has_alpha() {
            leaf.with_alpha()
        } else {
            leaf
        }
    }

    /// The alpha an image of this type is worked on with
    /// (`Encoding::working_color`): premultiplied, or none for a type without.
    pub fn working_alpha(&self) -> AlphaEncoding {
        if self.wrappers.with_alpha {
            AlphaEncoding::Premultiplied
        } else {
            AlphaEncoding::Opaque
        }
    }

    pub fn with_alpha(self) -> Self {
        Self {
            wrappers: Wrappers {
                with_alpha: true,
                ..self.wrappers
            },
            ..self
        }
    }

    /// The same kind and wrappers in `form` (a column's element is its type in
    /// `Form::Value`). Always valid: no form refuses a kind or a wrapper.
    pub fn in_form(self, form: Form) -> Self {
        Self { form, ..self }
    }

    pub fn allowing_infinity(self) -> Result<Self> {
        let wrappers = Wrappers {
            maybe_infinite: true,
            ..self.wrappers
        };
        Self::new(self.kind, self.form, wrappers)
    }

    pub fn optional(self) -> Self {
        self.optional_if(true)
    }

    /// Made optional when `optional`, unchanged otherwise.
    pub fn optional_if(self, optional: bool) -> Self {
        let wrappers = Wrappers {
            optional: self.wrappers.optional || optional,
            ..self.wrappers
        };
        Self { wrappers, ..self }
    }

    pub fn kind(&self) -> &ValueType {
        &self.kind
    }

    pub fn form(&self) -> &Form {
        &self.form
    }

    /// How the runtime stores these values. Errors on a function other than
    /// of one `Position2D` or one `Position3D`: no runtime pin stores one.
    pub fn storage(&self) -> Result<Storage> {
        self.stored_as().ok_or_else(|| {
            unsupported_error!(
                "storing a {}, a function other than of one position",
                SlotType::Leaf(self.clone())
            )
        })
    }

    /// How the runtime stores these values; `None` for a function other than
    /// of one `Position2D` or one `Position3D`, which no runtime pin stores.
    pub fn stored_as(&self) -> Option<Storage> {
        match &self.form {
            Form::Value => Some(Storage::Value),
            Form::List => Some(Storage::Buffer),
            _ if self.is_image() => Some(Storage::Image),
            _ if self.form.is_function_of(ValueType::Position3D) => Some(Storage::Volume),
            Form::Function { .. } => None,
        }
    }

    /// A function of one `Position2D`, whatever its kind.
    pub fn is_image(&self) -> bool {
        self.form.is_function_of(ValueType::Position2D)
    }

    pub fn wrappers(&self) -> Wrappers {
        self.wrappers
    }

    /// Wrappers only added, a subkind, and a form fitting the other's
    /// ([`Form::fits_into`]): a function's kind is its output, covariant.
    pub fn is_subtype_of(&self, other: &LeafType) -> bool {
        let (wrappers, others) = (self.wrappers, other.wrappers);
        self.form.fits_into(&other.form)
            && (!wrappers.optional || others.optional)
            && (!wrappers.with_alpha || others.with_alpha)
            && (!wrappers.maybe_infinite || others.maybe_infinite)
            && self.kind.is_subkind_of(&other.kind)
    }
}

impl From<LeafType> for SlotType {
    fn from(leaf: LeafType) -> Self {
        SlotType::Leaf(leaf)
    }
}

impl Form {
    /// The form `storage` stores.
    pub const fn of_storage(storage: Storage) -> Self {
        match storage {
            Storage::Value => Form::Value,
            Storage::Image => Form::Function {
                parameters: Parameters(Cow::Borrowed(POSITION_2D)),
            },
            Storage::Volume => Form::Function {
                parameters: Parameters(Cow::Borrowed(POSITION_3D)),
            },
            Storage::Buffer => Form::List,
        }
    }

    /// A function of exactly one parameter, of `parameter`.
    pub fn is_function_of(&self, parameter: ValueType) -> bool {
        match self {
            Form::Function { parameters } => {
                matches!(parameters.as_slice(), [only] if only.value_type == parameter)
            }
            Form::Value | Form::List => false,
        }
    }

    /// The same form; or a single value into a function, a constant function
    /// (a colour into an image input). A function fits a function of as many
    /// parameters when each of the other's is a subkind of its own -
    /// contravariant, since the other's caller passes them. A list fits only
    /// a list.
    pub fn fits_into(&self, other: &Form) -> bool {
        match (self, other) {
            (Form::Value, Form::Value | Form::Function { .. }) | (Form::List, Form::List) => true,
            (Form::Function { parameters }, Form::Function { parameters: others }) => {
                let (own, passed) = (parameters.as_slice(), others.as_slice());
                own.len() == passed.len()
                    && own
                        .iter()
                        .zip(passed)
                        .all(|(own, passed)| passed.value_type.is_subkind_of(&own.value_type))
            }
            (Form::Value | Form::Function { .. }, Form::List)
            | (Form::Function { .. } | Form::List, Form::Value)
            | (Form::List, Form::Function { .. }) => false,
        }
    }
}

impl Parameters {
    /// Errors on none, an id breaking the [`SlotId`] convention, or two
    /// sharing one id.
    pub fn new(parameters: Vec<Parameter>) -> Result<Self> {
        if parameters.is_empty() {
            return Err(user_error!(
                "a function has no parameter: a single value it would be"
            ));
        }
        for parameter in &parameters {
            SlotId::new(parameter.id.as_ref())?;
        }
        if let Some(duplicate) = first_duplicate(parameters.iter().map(|parameter| &parameter.id)) {
            return Err(user_error!(
                "two parameters of a function have the id `{duplicate}`"
            ));
        }
        Ok(Self(parameters.into()))
    }

    pub fn as_slice(&self) -> &[Parameter] {
        &self.0
    }
}

impl Bundle {
    /// `shared_extent`: the members that are no single value share one
    /// extent (one count, one size), as a Table's Lists or a material map's
    /// images do, so they share one form; its single members apply to the
    /// whole Bundle. Errors on no member - but for a Table of none sharing
    /// an extent, which every Table is a subtype of: a generic input's bound
    /// (`InputSlotContract::generic`) - two with one id, two playing one
    /// archetype part, or members of several forms sharing an extent.
    pub fn new(members: Vec<Member>, shared_extent: bool) -> Result<Self> {
        if members.is_empty() && !shared_extent {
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
            let mut forms = members
                .iter()
                .filter_map(|member| member.slot_type.as_leaf())
                .map(LeafType::form)
                .filter(|form| **form != Form::Value);
            if let Some(first) = forms.next()
                && forms.any(|form| form != first)
            {
                return Err(user_error!(
                    "the members of a Bundle sharing one extent have several forms"
                ));
            }
        }
        Ok(Self {
            members: members.into(),
            shared_extent,
        })
    }

    /// Members `BundleContract::new` already verified through [`Self::new`].
    pub(crate) fn from_verified_members(members: Vec<Member>, shared_extent: bool) -> Self {
        Self {
            members: members.into(),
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
            .filter(|member| member.slot_type.column_type().is_some())
    }

    /// Where the leaves of the member `id` sit among the Bundle's own
    /// (`SlotType::leaves`); `None` when it has no such member.
    pub fn leaf_range(&self, id: &SlotId) -> Option<Range<usize>> {
        let ranges = leaf_ranges(
            self.members
                .iter()
                .map(|member| member.slot_type.leaf_count()),
        );
        self.members
            .iter()
            .zip(ranges)
            .find_map(|(member, range)| (&member.id == id).then_some(range))
    }

    /// The member standing for `wanted`: with a role, the one member playing
    /// it, never one merely named like it; without, the one with its id.
    /// Roles are deduced from ids where the Bundle is made (a CSV's
    /// `position` column). See `306-Function Types.md`.
    pub(crate) fn find(&self, wanted: &Member) -> MemberMatch<'_> {
        if let Some(role) = &wanted.role {
            return self.member_playing(role);
        }
        match self.members.iter().find(|member| member.id == wanted.id) {
            Some(member) => MemberMatch::Found(member),
            None => MemberMatch::Missing,
        }
    }

    /// The one member playing `role`.
    pub(crate) fn member_playing(&self, role: &Role) -> MemberMatch<'_> {
        let mut playing = (self.members.iter()).filter(|member| member.role.as_ref() == Some(role));
        match (playing.next(), playing.next()) {
            (Some(member), None) => MemberMatch::Found(member),
            (Some(_), Some(_)) => MemberMatch::Ambiguous,
            (None, _) => MemberMatch::Missing,
        }
    }

    pub fn has_shared_extent(&self) -> bool {
        self.shared_extent
    }
}

impl SlotType {
    /// [`crate::Table::with_columns_of`], of two Tables. A user error when
    /// either is no Table.
    pub fn with_columns_of(&self, added: &SlotType) -> Result<SlotType> {
        match (self.as_table(), added.as_table()) {
            (Some(table), Some(added)) => Ok(table.with_columns_of(&added)?.slot_type()),
            _ => Err(user_error!(
                "the columns of a {added} are added to a {self}, but only a Table has columns"
            )),
        }
    }
}

impl ValueType {
    /// What the user reads it as: "Number", "Position 2D".
    pub fn label(&self) -> &'static str {
        match self {
            ValueType::Number => "Number",
            ValueType::Integer => "Integer",
            ValueType::Index => "Index",
            ValueType::Normalized => "Normalized",
            ValueType::SignedNormalized => "Signed Normalized",
            ValueType::Bool => "Bool",
            ValueType::Text => "Text",
            ValueType::RichText => "Rich Text",
            ValueType::Path => "Path",
            ValueType::Enum => "Enum",
            ValueType::Event => "Event",
            ValueType::Color => "Color",
            ValueType::Radiance => "Radiance",
            ValueType::Angle => "Angle",
            ValueType::Length => "Length",
            ValueType::Position2D => "Position 2D",
            ValueType::Position3D => "Position 3D",
            ValueType::Displacement2D => "Displacement 2D",
            ValueType::Direction2D => "Direction 2D",
            ValueType::Direction3D => "Direction 3D",
            ValueType::Rotation2D => "Rotation 2D",
            ValueType::Frequency => "Frequency",
            ValueType::Size2D => "Size 2D",
            ValueType::ImageSize => "Image Size",
            ValueType::ImageEncoding => "Image Encoding",
            ValueType::TimePoint => "Time Point",
            ValueType::Duration => "Duration",
            ValueType::Date => "Date",
            ValueType::Depth => "Depth",
            ValueType::RelativeDepth => "Relative Depth",
            ValueType::Vector2 => "Vector 2",
            ValueType::Vector3 => "Vector 3",
            ValueType::Vector4 => "Vector 4",
            ValueType::IntVector2 => "Integer Vector 2",
            ValueType::IntVector3 => "Integer Vector 3",
            ValueType::IntVector4 => "Integer Vector 4",
            ValueType::Matrix3 => "Matrix 3",
            ValueType::Matrix4 => "Matrix 4",
        }
    }

    /// What a saved document or a script names it by: "number",
    /// "position_2d". Stable, unlike [`Self::label`].
    pub fn id(&self) -> &'static str {
        match self {
            ValueType::Number => "number",
            ValueType::Integer => "integer",
            ValueType::Index => "index",
            ValueType::Normalized => "normalized",
            ValueType::SignedNormalized => "signed_normalized",
            ValueType::Bool => "bool",
            ValueType::Text => "text",
            ValueType::RichText => "rich_text",
            ValueType::Path => "path",
            ValueType::Enum => "enum",
            ValueType::Event => "event",
            ValueType::Color => "color",
            ValueType::Radiance => "radiance",
            ValueType::Angle => "angle",
            ValueType::Length => "length",
            ValueType::Position2D => "position_2d",
            ValueType::Position3D => "position_3d",
            ValueType::Displacement2D => "displacement_2d",
            ValueType::Direction2D => "direction_2d",
            ValueType::Direction3D => "direction_3d",
            ValueType::Rotation2D => "rotation_2d",
            ValueType::Frequency => "frequency",
            ValueType::Size2D => "size_2d",
            ValueType::ImageSize => "image_size",
            ValueType::ImageEncoding => "image_encoding",
            ValueType::TimePoint => "time_point",
            ValueType::Duration => "duration",
            ValueType::Date => "date",
            ValueType::Depth => "depth",
            ValueType::RelativeDepth => "relative_depth",
            ValueType::Vector2 => "vector_2",
            ValueType::Vector3 => "vector_3",
            ValueType::Vector4 => "vector_4",
            ValueType::IntVector2 => "integer_vector_2",
            ValueType::IntVector3 => "integer_vector_3",
            ValueType::IntVector4 => "integer_vector_4",
            ValueType::Matrix3 => "matrix_3",
            ValueType::Matrix4 => "matrix_4",
        }
    }

    /// The kinds with a [`crate::Domain`], which alone may be infinite.
    pub fn is_numeric(&self) -> bool {
        crate::Domain::of_kind(self).is_some()
    }

    /// `Color` or `Radiance`: what a colour encoding stores.
    pub fn is_color(&self) -> bool {
        matches!(self, ValueType::Color | ValueType::Radiance)
    }

    /// Whether its encoding has a choice beyond its width (a colour's space,
    /// an angle's unit, a direction's frame): what every reader of it
    /// declares it accepts and every producer of it what it produces. A
    /// shader's type says only its width.
    pub fn has_encoding_choice(&self) -> bool {
        match self {
            ValueType::Color
            | ValueType::Radiance
            | ValueType::Angle
            | ValueType::Rotation2D
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Direction3D
            | ValueType::Position3D => true,
            // TODO(Slots) a length's unit is a choice too, declared once the
            // length units are designed: `LengthUnit` is only
            // `Pixels | Meters`, which a particle's position is in neither.
            ValueType::Length
            | ValueType::Position2D
            | ValueType::Displacement2D
            | ValueType::Size2D => false,
            ValueType::Number
            | ValueType::Integer
            | ValueType::Index
            | ValueType::Normalized
            | ValueType::SignedNormalized
            | ValueType::Bool
            | ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Enum
            | ValueType::Event
            | ValueType::Direction2D
            | ValueType::Frequency
            | ValueType::ImageSize
            | ValueType::ImageEncoding
            | ValueType::Date
            | ValueType::Depth
            | ValueType::RelativeDepth
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4
            | ValueType::IntVector2
            | ValueType::IntVector3
            | ValueType::IntVector4
            | ValueType::Matrix3
            | ValueType::Matrix4 => false,
        }
    }

    /// `self` is `other`, or reaches it through the direct subkind relations
    /// ([`superkinds`]).
    pub fn is_subkind_of(&self, other: &ValueType) -> bool {
        self == other
            || superkinds(*self)
                .iter()
                .any(|superkind| superkind.is_subkind_of(other))
    }

    /// The kind a value of it is held as: an `Index` as an `Integer`, having
    /// no encoding or value of its own, every other kind as itself.
    pub fn held_as(self) -> ValueType {
        match self {
            ValueType::Index => ValueType::Integer,
            kind => kind,
        }
    }

    /// Whether its numbers are whole: fitted into a domain, dragged and
    /// stored as integers.
    pub fn is_integer(self) -> bool {
        matches!(
            self,
            ValueType::Integer
                | ValueType::Index
                | ValueType::IntVector2
                | ValueType::IntVector3
                | ValueType::IntVector4
                | ValueType::ImageSize
        )
    }

    /// How many numbers a value of it is; `None` for a kind not made of
    /// numbers.
    pub fn component_count(self) -> Option<u8> {
        match self {
            ValueType::Number
            | ValueType::Integer
            | ValueType::Index
            | ValueType::Normalized
            | ValueType::SignedNormalized
            | ValueType::Bool
            | ValueType::Angle
            | ValueType::Length
            | ValueType::Rotation2D
            | ValueType::Frequency
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Date
            | ValueType::Depth
            | ValueType::RelativeDepth => Some(1),
            ValueType::Position2D
            | ValueType::Displacement2D
            | ValueType::Direction2D
            | ValueType::Size2D
            | ValueType::ImageSize
            | ValueType::Vector2
            | ValueType::IntVector2 => Some(2),
            ValueType::Position3D
            | ValueType::Direction3D
            | ValueType::Vector3
            | ValueType::IntVector3 => Some(3),
            ValueType::Vector4 | ValueType::IntVector4 | ValueType::Color | ValueType::Radiance => {
                Some(4)
            }
            ValueType::Matrix3 => Some(9),
            ValueType::Matrix4 => Some(16),
            ValueType::Text
            | ValueType::RichText
            | ValueType::Path
            | ValueType::Enum
            | ValueType::Event
            | ValueType::ImageEncoding => None,
        }
    }

    /// The kinds it converts into directly, with a single sensible reading:
    /// the steps of a subtype conversion.
    pub fn superkinds(self) -> &'static [ValueType] {
        superkinds(self)
    }
}

/// The kinds `kind` converts into with a single sensible reading: a value kept
/// (`Integer` into `Number`), a greyscale read as grey (`Number` into
/// `Color`), a `Color` read as `Radiance` (1 is the reference white), a
/// meaningful vector read as a generic one.
fn superkinds(kind: ValueType) -> &'static [ValueType] {
    match kind {
        ValueType::Index => &[ValueType::Integer],
        // False 0, true 1: black or white once a colour (`292-Bool Wires.md`).
        ValueType::Integer | ValueType::Bool => &[ValueType::Number],
        // `Normalized` is no subkind of `Number` (two readings: as is,
        // remapped), so it lists `Color` itself rather than reaching it
        // through `Number`.
        ValueType::Normalized | ValueType::Number => &[ValueType::Color],
        ValueType::Color => &[ValueType::Radiance],
        ValueType::Text => &[ValueType::RichText],
        ValueType::ImageSize => &[ValueType::Size2D, ValueType::IntVector2],
        ValueType::Position2D
        | ValueType::Displacement2D
        | ValueType::Direction2D
        | ValueType::Size2D
        | ValueType::IntVector2 => &[ValueType::Vector2],
        ValueType::Position3D | ValueType::Direction3D | ValueType::IntVector3 => {
            &[ValueType::Vector3]
        }
        ValueType::IntVector4 => &[ValueType::Vector4],
        ValueType::SignedNormalized
        | ValueType::RichText
        | ValueType::Path
        | ValueType::Enum
        | ValueType::Event
        | ValueType::Radiance
        | ValueType::Angle
        | ValueType::Length
        | ValueType::Rotation2D
        | ValueType::Frequency
        | ValueType::TimePoint
        | ValueType::Duration
        | ValueType::Date
        | ValueType::Depth
        | ValueType::RelativeDepth
        | ValueType::ImageEncoding
        | ValueType::Vector2
        | ValueType::Vector3
        | ValueType::Vector4
        | ValueType::Matrix3
        | ValueType::Matrix4 => &[],
    }
}

/// The serialized form, checked by [`LeafType::new`] when read: a single
/// value by default, a function when it lists `parameters`, a `List` when
/// `list` is set - an image is `{kind: "Color", parameters: [{id:
/// "position", type: "Position2D"}]}`.
#[derive(Serialize, Deserialize)]
struct LeafTypeParts {
    kind: ValueType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    parameters: Option<Vec<Parameter>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    list: bool,
    #[serde(flatten)]
    wrappers: Wrappers,
}

impl TryFrom<LeafTypeParts> for LeafType {
    type Error = utils::Error;
    fn try_from(parts: LeafTypeParts) -> Result<Self> {
        let form = match (parts.parameters, parts.list) {
            (None, false) => Form::Value,
            (None, true) => Form::List,
            (Some(parameters), false) => Form::Function {
                parameters: Parameters::new(parameters)?,
            },
            (Some(_), true) => {
                return Err(user_error!(
                    "a type is a function of parameters or a list, never both"
                ));
            }
        };
        LeafType::new(parts.kind, form, parts.wrappers)
    }
}

impl From<LeafType> for LeafTypeParts {
    fn from(leaf: LeafType) -> Self {
        let (parameters, list) = match leaf.form {
            Form::Value => (None, false),
            Form::List => (None, true),
            Form::Function { parameters } => (Some(parameters.0.into_owned()), false),
        };
        Self {
            kind: leaf.kind,
            parameters,
            list,
            wrappers: leaf.wrappers,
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
            members: bundle.members.to_vec(),
            shared_extent: bundle.shared_extent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ArchetypePart, ElementRole};

    fn single(kind: ValueType) -> LeafType {
        LeafType::single(kind)
    }

    fn member(id: &str, slot_type: SlotType, role: Option<Role>) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type,
            role,
        }
    }

    fn depth_member(id: &str) -> Member {
        member(id, SlotType::single(ValueType::Depth), None)
    }

    fn column(id: &str, kind: ValueType, role: Option<Role>) -> Member {
        member(id, SlotType::Leaf(LeafType::list(kind)), role)
    }

    fn position() -> Option<Role> {
        Some(Role::Element(ElementRole::Position))
    }

    fn table(columns: Vec<Member>, table_wide: Vec<Member>) -> Result<SlotType> {
        crate::Table::new(columns, table_wide).map(|table| table.slot_type())
    }

    /// A Table of no column is what "any Table" is: every Table is a subtype
    /// of it, and nothing else is.
    #[test]
    fn every_table_is_a_subtype_of_the_empty_table() {
        let any_table = table(vec![], vec![]).unwrap();
        let positions = table(
            vec![member(
                "position",
                SlotType::column_of(ValueType::Vector2),
                position(),
            )],
            vec![],
        )
        .unwrap();
        assert!(positions.is_subtype_of(&any_table));
        let unshared = SlotType::bundle(Bundle::new(vec![depth_member("depth")], false).unwrap());
        assert!(!unshared.is_subtype_of(&any_table));
        assert!(!SlotType::single(ValueType::Number).is_subtype_of(&any_table));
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
                column("where", ValueType::Position2D, position()),
                column(
                    "speed",
                    ValueType::Displacement2D,
                    Some(Role::Element(ElementRole::Velocity)),
                ),
            ],
            vec![],
        )
        .unwrap();
        let positions = table(
            vec![column("position", ValueType::Vector2, position())],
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
                column("a", ValueType::Position2D, position()),
                column("b", ValueType::Position2D, position()),
            ],
            vec![],
        )
        .unwrap();
        let positions =
            table(vec![column("a", ValueType::Position2D, position())], vec![]).unwrap();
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
            column("position", ValueType::Position3D, position()),
            column("uv", ValueType::Vector2, None),
        ]);
        let wanted = mesh(vec![column("position", ValueType::Position3D, position())]);
        assert!(full.is_subtype_of(&wanted));
        assert!(!wanted.is_subtype_of(&full));
    }

    /// Columns of one length are a promise a Bundle of loose buffers does not
    /// make: it plugs into no Table, though a Table plugs into it.
    #[test]
    fn a_bundle_sharing_an_extent_takes_only_one_sharing_it() {
        let columns = || vec![column("a", ValueType::Number, None)];
        let shared = table(columns(), vec![]).unwrap();
        let loose = SlotType::bundle(Bundle::new(columns(), false).unwrap());
        assert!(!loose.is_subtype_of(&shared));
        assert!(shared.is_subtype_of(&loose));
        assert_eq!(loose.matched_indices(&shared), None);
        assert_eq!(shared.matched_indices(&loose), Some(vec![0]));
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

    impl SlotType {
        /// What [`SlotType::matched_leaves`] matches, by index.
        fn matched_indices(&self, wanted: &SlotType) -> Option<Vec<usize>> {
            self.matched_leaves(wanted)
                .map(|leaves| leaves.iter().map(|leaf| leaf.produced_index).collect())
        }
    }

    fn image_member(id: &str) -> Member {
        member(id, SlotType::RADIANCE_IMAGE, None)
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
        assert!(SlotType::RADIANCE_IMAGE.leaves()[0].0.is_root());
    }

    /// Each leaf asked for is found in the producer, in the order asked,
    /// whatever the producer's order; an extra member is skipped.
    #[test]
    fn the_leaves_matched_in_a_bigger_bundle_are_found_by_member() {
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
        assert_eq!(produced.matched_indices(&wanted), Some(vec![2, 0]));
        assert_eq!(wanted.matched_indices(&produced), None);
        assert_eq!(produced.matched_indices(&SlotType::RADIANCE_IMAGE), None);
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
            member("a", SlotType::RADIANCE_IMAGE, output.clone()),
            member("b", SlotType::RADIANCE_IMAGE, output),
        ];
        assert!(Bundle::new(twice, false).is_err());
    }

    #[test]
    fn members_sharing_an_extent_share_a_shape() {
        let image = member("image", SlotType::RADIANCE_IMAGE, None);
        let buffer = column("buffer", ValueType::Number, None);
        assert!(Bundle::new(vec![image.clone(), buffer.clone()], true).is_err());
        assert!(Bundle::new(vec![image, buffer], false).is_ok());
        assert!(
            table(
                vec![member("image", SlotType::RADIANCE_IMAGE, None)],
                vec![]
            )
            .is_err()
        );
    }

    #[test]
    fn only_numeric_kinds_can_be_infinite() {
        assert!(single(ValueType::Integer).allowing_infinity().is_ok());
        assert!(single(ValueType::Duration).allowing_infinity().is_ok());
        assert!(single(ValueType::Text).allowing_infinity().is_err());
    }

    /// The subkind relations, transitive ones included.
    #[test]
    fn subkinds_follow_the_single_sensible_conversions() {
        let subkind = |kind: ValueType, of: ValueType| kind.is_subkind_of(&of);
        assert!(subkind(ValueType::Integer, ValueType::Number));
        assert!(subkind(ValueType::Number, ValueType::Color));
        assert!(subkind(ValueType::Color, ValueType::Radiance));
        assert!(subkind(ValueType::Number, ValueType::Radiance));
        assert!(subkind(ValueType::Normalized, ValueType::Color));
        assert!(subkind(ValueType::ImageSize, ValueType::Size2D));
        assert!(subkind(ValueType::ImageSize, ValueType::Vector2));
        assert!(subkind(ValueType::Position2D, ValueType::Vector2));
        assert!(subkind(ValueType::Text, ValueType::RichText));
        // Two readings, so a wire policy, never a subtype.
        assert!(!subkind(ValueType::Normalized, ValueType::Number));
        assert!(!subkind(ValueType::Radiance, ValueType::Color));
        assert!(!subkind(ValueType::Vector2, ValueType::Position2D));
        assert!(!subkind(ValueType::Number, ValueType::Integer));
    }

    #[test]
    fn a_wrapper_can_be_added_by_a_subtype_but_never_dropped() {
        let number = single(ValueType::Number);
        let optional = number.clone().optional();
        let with_alpha = number.clone().with_alpha();
        let infinite = number.clone().allowing_infinity().unwrap();
        for wrapped in [optional, with_alpha, infinite] {
            assert!(number.is_subtype_of(&wrapped));
            assert!(!wrapped.is_subtype_of(&number));
        }
    }

    #[test]
    fn a_single_value_is_a_constant_function_but_never_a_list() {
        let color = single(ValueType::Color);
        let image = LeafType::image(ValueType::Color);
        let list = LeafType::list(ValueType::Color);
        assert!(color.is_subtype_of(&image));
        assert!(!image.is_subtype_of(&color));
        assert!(!color.is_subtype_of(&list));
        assert!(!list.is_subtype_of(&color));
        assert!(!list.is_subtype_of(&image));
        assert!(!image.is_subtype_of(&list));
    }

    fn function_of(parameters: &[ValueType], kind: ValueType) -> LeafType {
        let parameters: Vec<Parameter> = parameters
            .iter()
            .enumerate()
            .map(|(index, value_type)| Parameter {
                id: format!("p{index}").into(),
                value_type: *value_type,
            })
            .collect();
        LeafType::new(
            kind,
            Form::Function {
                parameters: Parameters::new(parameters).unwrap(),
            },
            Wrappers::NONE,
        )
        .unwrap()
    }

    /// Covariant in its output: a function giving `Color`s is one giving
    /// `Radiance`, never the reverse.
    #[test]
    fn a_function_is_covariant_in_its_output() {
        let color = LeafType::image(ValueType::Color);
        let radiance = LeafType::image(ValueType::Radiance);
        assert!(color.is_subtype_of(&radiance));
        assert!(!radiance.is_subtype_of(&color));
    }

    /// Contravariant in its parameters: a function of a `Number` takes the
    /// `Integer` a caller of a function of an `Integer` passes, never the
    /// reverse.
    #[test]
    fn a_function_is_contravariant_in_its_parameters() {
        let of_number = function_of(&[ValueType::Number], ValueType::Color);
        let of_integer = function_of(&[ValueType::Integer], ValueType::Color);
        assert!(of_number.is_subtype_of(&of_integer));
        assert!(!of_integer.is_subtype_of(&of_number));
    }

    #[test]
    fn a_function_of_another_arity_does_not_fit() {
        let of_one = function_of(&[ValueType::Color], ValueType::Color);
        let of_two = function_of(&[ValueType::Color, ValueType::Color], ValueType::Color);
        assert!(!of_one.is_subtype_of(&of_two));
        assert!(!of_two.is_subtype_of(&of_one));
    }

    #[test]
    fn a_list_is_covariant_in_its_elements() {
        let normalized = LeafType::list(ValueType::Normalized);
        let colors = LeafType::list(ValueType::Color);
        assert!(normalized.is_subtype_of(&colors));
        assert!(!colors.is_subtype_of(&normalized));
    }

    #[test]
    fn only_a_function_of_one_position_is_stored() {
        assert_eq!(single(ValueType::Color).storage().unwrap(), Storage::Value);
        assert_eq!(
            LeafType::image(ValueType::Color).storage().unwrap(),
            Storage::Image
        );
        assert_eq!(
            LeafType::stored(ValueType::Number, Storage::Volume)
                .storage()
                .unwrap(),
            Storage::Volume
        );
        assert_eq!(
            LeafType::list(ValueType::Number).storage().unwrap(),
            Storage::Buffer
        );
        assert!(
            function_of(&[ValueType::Number], ValueType::Number)
                .storage()
                .is_err()
        );
        assert!(
            function_of(
                &[ValueType::Position2D, ValueType::Position2D],
                ValueType::Number
            )
            .storage()
            .is_err()
        );
    }

    #[test]
    fn a_function_type_reads_as_arrows() {
        let image = SlotType::Leaf(LeafType::image(ValueType::Color)).to_string();
        assert!(image.contains("Position 2D") && image.contains("->") && image.contains("Color"));
        let list = SlotType::column_of(ValueType::Number).to_string();
        assert!(list.contains("List") && list.contains("Number"));
    }

    #[test]
    fn a_leaf_type_read_from_json_is_checked() {
        let image = serde_json::json!({
            "kind": "Color",
            "parameters": [{"id": "position", "type": "Position2D"}],
            "with_alpha": true,
        });
        assert_eq!(
            serde_json::from_value::<LeafType>(image).unwrap(),
            LeafType::COLOR_IMAGE
        );
        let infinite_text = serde_json::json!({"kind": "Text", "maybe_infinite": true});
        assert!(serde_json::from_value::<LeafType>(infinite_text).is_err());
        let both = serde_json::json!({"kind": "Color", "parameters": [], "list": true});
        assert!(serde_json::from_value::<LeafType>(both).is_err());
        let no_parameter = serde_json::json!({"kind": "Color", "parameters": []});
        assert!(serde_json::from_value::<LeafType>(no_parameter).is_err());
        let bad_id = serde_json::json!({
            "kind": "Color",
            "parameters": [{"id": "Not Snake", "type": "Position2D"}],
        });
        assert!(serde_json::from_value::<LeafType>(bad_id).is_err());
    }

    #[test]
    fn a_leaf_type_writes_what_it_reads() {
        for leaf in [
            LeafType::COLOR_IMAGE,
            LeafType::list(ValueType::Index),
            single(ValueType::Number).optional(),
        ] {
            let written = serde_json::to_value(&leaf).unwrap();
            assert_eq!(serde_json::from_value::<LeafType>(written).unwrap(), leaf);
        }
    }

    /// What it writes, it parses back, members and all; a path naming an id
    /// against the convention does not parse.
    #[test]
    fn a_slot_path_parses_what_it_writes() {
        let path = SlotPath::of_slot(SlotId::new("transform").unwrap())
            .then(&SlotId::new("position").unwrap())
            .then(&SlotId::new("x").unwrap());
        assert_eq!(SlotPath::parse(&path.to_string()).unwrap(), path);
        assert_eq!(path.parent().unwrap().parent().unwrap().parent(), None);
        assert!(SlotPath::parse("transform..x").is_err());
        assert!(SlotPath::parse("").is_err());
    }

    /// A member of an optional Bundle is optional, however deep.
    #[test]
    fn a_member_type_is_optional_within_an_optional_bundle() {
        let inner = SlotType::bundle(Bundle::new(vec![depth_member("depth")], false).unwrap());
        let outer =
            SlotType::bundle(Bundle::new(vec![member("inner", inner, None)], false).unwrap())
                .optional();
        let inner_id = SlotId::new("inner").unwrap();
        let path = MemberPath::root()
            .then(&inner_id)
            .then(&SlotId::new("depth").unwrap());
        assert_eq!(
            outer.member_type(&path),
            Some(SlotType::single(ValueType::Depth).optional())
        );
        let missing = MemberPath::root().then(&SlotId::new("nope").unwrap());
        assert_eq!(outer.member_type(&missing), None);
    }

    #[test]
    fn a_kind_counts_its_numbers() {
        assert_eq!(ValueType::Number.component_count(), Some(1));
        assert_eq!(ValueType::Duration.component_count(), Some(1));
        assert_eq!(ValueType::Position2D.component_count(), Some(2));
        assert_eq!(ValueType::Direction3D.component_count(), Some(3));
        assert_eq!(ValueType::Text.component_count(), None);
    }
}
