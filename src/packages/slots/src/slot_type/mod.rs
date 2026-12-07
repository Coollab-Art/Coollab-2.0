mod form;
mod paths;
mod value_type;

pub use form::*;
pub use paths::*;
pub use value_type::*;

use crate::{AlphaEncoding, ElementRole, Encoding, FunctionSignature, NamedTable, Role, SlotId};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;
use utils::{Result, first_duplicate, user_error};

/// What a slot holds: values of one ValueType in a form, wrapped, a Bundle of
/// named members, or a scene called as a function. See `247-Slot Types.md`.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
pub enum SlotType {
    Leaf(LeafType),
    Bundle {
        bundle: Bundle,
        optional: bool,
    },
    /// A scene called as a function of a signature: no data, but code compiled into the scene
    /// calling it, so it has no leaf.
    Function(Arc<FunctionSignature>),
}

/// A ValueType, a form, and the wrappers as flags so they never nest. Built
/// through [`LeafType::new`], which refuses the combinations the fields
/// alone allow, so every `LeafType` is valid. A function's ValueType is its
/// output's.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "LeafTypeParts", into = "LeafTypeParts")]
pub struct LeafType {
    value_type: ValueType,
    form: Form,
    wrappers: Wrappers,
}

/// What wraps a slot's ValueType.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Wrappers {
    pub with_alpha: bool,
    /// Infinity is a value of its own (an infinite repeat count, a clip that
    /// never ends), not one an encoding stores.
    pub maybe_infinite: bool,
    pub optional: bool,
}

/// Named members produced and requested together. It has no form, alpha
/// or infinity of its own: a Bundle of Lists sharing an extent is a Table.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Serialize, Deserialize)]
#[serde(try_from = "BundleParts", into = "BundleParts")]
pub struct Bundle {
    /// Shared: a Bundle type is cloned with every pin and HirNode carrying it.
    members: Arc<[Member]>,
    shared_extent: bool,
    /// The name it is known by (`KeyframeTable<Color>`), which a widget picks its look by: no
    /// part of its matching, which stays structural.
    named: Option<NamedTable>,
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
        ElementRole::from_name(id.as_str()).map(Role::Element)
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

    /// One value of `value_type`, with no wrapper.
    pub const fn single(value_type: ValueType) -> Self {
        SlotType::Leaf(LeafType::single(value_type))
    }

    /// An image of `value_type`.
    pub const fn image(value_type: ValueType) -> Self {
        SlotType::Leaf(LeafType::image(value_type))
    }

    /// A column of `value_type`: a `List` of its values, with no wrapper.
    pub const fn column_of(value_type: ValueType) -> Self {
        SlotType::Leaf(LeafType::list(value_type))
    }

    /// A column of values stored as `element`: of its ValueType, with alpha where it has one.
    pub fn column_holding(element: &Encoding) -> Self {
        SlotType::Leaf(LeafType::holding(element, Form::List))
    }

    pub fn bundle(bundle: impl Into<Bundle>) -> Self {
        SlotType::Bundle {
            bundle: bundle.into(),
            optional: false,
        }
    }

    /// The ValueType of a single value, wrapped or not; `None` for a function, a
    /// list or a Bundle.
    pub fn single_value_type(&self) -> Option<&ValueType> {
        self.as_leaf()
            .filter(|leaf| *leaf.form() == Form::Value)
            .map(LeafType::value_type)
    }

    /// The type of a column (a `List`); `None` for any other type.
    pub fn column_type(&self) -> Option<&LeafType> {
        self.as_leaf().filter(|leaf| *leaf.form() == Form::List)
    }

    /// A function of a `Position2D`, of any ValueType, wrapped or not.
    pub fn is_image(&self) -> bool {
        self.as_leaf().is_some_and(LeafType::is_image)
    }

    /// A single Event, wrapped or not.
    pub fn is_event(&self) -> bool {
        self.single_value_type() == Some(&ValueType::Event)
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
            SlotType::Function(signature) => SlotType::Function(signature),
        }
    }

    pub fn is_optional(&self) -> bool {
        match self {
            SlotType::Leaf(leaf) => leaf.wrappers.optional,
            SlotType::Bundle { optional, .. } => *optional,
            SlotType::Function(_) => false,
        }
    }

    /// The leaf type, unless this is a Bundle or a function's signature.
    pub fn as_leaf(&self) -> Option<&LeafType> {
        match self {
            SlotType::Leaf(leaf) => Some(leaf),
            SlotType::Bundle { .. } | SlotType::Function(_) => None,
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
            SlotType::Function(_) => Vec::new(),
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
            SlotType::Function(_) => 0,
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
    /// to convert: the same type, an image of a subtype, a function of a Number
    /// called with a percentage ([`Form::calls_unconverted_as`]), or a Bundle holding
    /// every member `target` asks ([`Self::matched_leaves`]), each connecting
    /// as it is to the member it is found for. Its other members are not
    /// wired.
    // TODO(Slots) the subtype plugs through an explicit conversion op,
    // empty when the bits are the same, once the compiler inserts them;
    // until then an image of any ValueType is one RGBA texture, which nothing
    // converts.
    pub fn connects_as_is(&self, target: &SlotType) -> bool {
        match (self, target) {
            (produced, expected)
                if produced.is_image()
                    && expected.is_image()
                    && produced.is_optional() == expected.is_optional() =>
            {
                produced.is_subtype_of(expected)
            }
            // A function's parameters are named by its author: a caller passes them by position.
            (SlotType::Leaf(produced), SlotType::Leaf(expected))
                if matches!(produced.form(), Form::Function { .. }) =>
            {
                produced.value_type() == expected.value_type()
                    && produced.wrappers() == expected.wrappers()
                    && produced.form().calls_unconverted_as(expected.form())
            }
            (SlotType::Bundle { .. }, SlotType::Bundle { .. }) => {
                self.is_optional() == target.is_optional()
                    && self.matched_leaves(target).is_some_and(|leaves| {
                        leaves.into_iter().all(|leaf| {
                            SlotType::Leaf(leaf.produced)
                                .connects_as_is(&SlotType::Leaf(leaf.wanted))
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
            // A function is a subtype only of its own signature, and has no leaf to match.
            (SlotType::Function(signature), SlotType::Function(wanted)) => {
                (signature == wanted).then_some(())
            }
            (SlotType::Leaf(_), SlotType::Bundle { .. } | SlotType::Function(_))
            | (SlotType::Bundle { .. }, SlotType::Leaf(_) | SlotType::Function(_))
            | (SlotType::Function(_), SlotType::Leaf(_) | SlotType::Bundle { .. }) => None,
        }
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
                let mut element = leaf.value_type().label().to_owned();
                if wrappers.with_alpha {
                    element += " with alpha";
                }
                if wrappers.maybe_infinite {
                    element += " or infinity";
                }
                let described = match leaf.form() {
                    Form::Value => element,
                    Form::List => format!("List<{element}>"),
                    Form::Function { parameters } => format!("{parameters} -> {element}"),
                };
                (wrappers.optional, described)
            }
            SlotType::Bundle {
                bundle: Bundle {
                    named: Some(named), ..
                },
                optional,
            } => (*optional, named.label()),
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
            SlotType::Function(signature) => (false, signature.to_string()),
        };
        if optional {
            write!(formatter, "optional {described}")
        } else {
            formatter.write_str(&described)
        }
    }
}

impl LeafType {
    /// `Radiance` with alpha, the widest colour ValueType, which every colour
    /// image is a subtype of: what an image of any colour is declared until
    /// a placement binds it.
    pub const RADIANCE_IMAGE: LeafType = LeafType::of_with_alpha(ValueType::Radiance, Form::IMAGE);
    /// `Color`s with alpha: what an ISF reads and shows.
    pub const COLOR_IMAGE: LeafType = LeafType::of_with_alpha(ValueType::Color, Form::IMAGE);

    /// Errors on an infinite ValueType that is not numeric.
    pub fn new(value_type: ValueType, form: Form, wrappers: Wrappers) -> Result<Self> {
        if wrappers.maybe_infinite && !value_type.is_numeric() {
            return Err(user_error!("{value_type:?} cannot be infinite"));
        }
        Ok(Self {
            value_type,
            form,
            wrappers,
        })
    }

    pub const fn single(value_type: ValueType) -> Self {
        Self::of(value_type, Form::Value)
    }

    /// A function of a `Position2D` giving `value_type`.
    pub const fn image(value_type: ValueType) -> Self {
        Self::of(value_type, Form::IMAGE)
    }

    /// [`Self::of`] with alpha, for a constant: `with_alpha` cannot be a
    /// const fn, a `LeafType` having drop glue (a function's parameters).
    pub const fn of_with_alpha(value_type: ValueType, form: Form) -> Self {
        Self {
            value_type,
            form,
            wrappers: Wrappers {
                with_alpha: true,
                ..Wrappers::NONE
            },
        }
    }

    /// A `List` of `value_type`.
    pub const fn list(value_type: ValueType) -> Self {
        Self::of(value_type, Form::List)
    }

    /// `value_type` in `form`, with no wrapper: always valid, since only infinity
    /// is refused to some ValueTypes.
    pub const fn of(value_type: ValueType, form: Form) -> Self {
        Self {
            value_type,
            form,
            wrappers: Wrappers::NONE,
        }
    }

    /// Values of the ValueType `encoding` stores, in `form`, with alpha where it
    /// stores one: the type whose values it holds exactly.
    pub fn holding(encoding: &Encoding, form: Form) -> Self {
        let leaf = Self::of(encoding.value_type(), form);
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
        self.with_alpha_if(true)
    }

    /// Given an alpha when `with_alpha`, unchanged otherwise.
    pub fn with_alpha_if(self, with_alpha: bool) -> Self {
        Self {
            wrappers: Wrappers {
                with_alpha: self.wrappers.with_alpha || with_alpha,
                ..self.wrappers
            },
            ..self
        }
    }

    /// The same ValueType and wrappers in `form` (a column's element is its type in
    /// `Form::Value`). Always valid: no form refuses a ValueType or a wrapper.
    pub fn in_form(self, form: Form) -> Self {
        Self { form, ..self }
    }

    pub fn allowing_infinity(self) -> Result<Self> {
        let wrappers = Wrappers {
            maybe_infinite: true,
            ..self.wrappers
        };
        Self::new(self.value_type, self.form, wrappers)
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

    pub fn value_type(&self) -> &ValueType {
        &self.value_type
    }

    pub fn form(&self) -> &Form {
        &self.form
    }

    /// A function of one `Position2D`, whatever its ValueType.
    pub fn is_image(&self) -> bool {
        self.form.is_image()
    }

    /// An image of colours: what reads transparent where nothing is wired into it, as an image
    /// stored does. Any other image - a shape's distances - has no such value, so an input taking
    /// one needs something wired, or a default.
    pub fn is_color_image(&self) -> bool {
        self.is_image() && self.value_type.is_color()
    }

    pub fn wrappers(&self) -> Wrappers {
        self.wrappers
    }

    /// The same type, whatever its parameters are named ([`Form::is_same_as`]).
    pub fn is_same_type_as(&self, other: &LeafType) -> bool {
        self.value_type == other.value_type
            && self.wrappers == other.wrappers
            && self.form.is_same_as(&other.form)
    }

    /// Wrappers only added, a subtype, and a form fitting the other's
    /// ([`Form::fits_into`]): a function's ValueType is its output, covariant.
    pub fn is_subtype_of(&self, other: &LeafType) -> bool {
        let (wrappers, others) = (self.wrappers, other.wrappers);
        self.form.fits_into(&other.form)
            && (!wrappers.optional || others.optional)
            && (!wrappers.with_alpha || others.with_alpha)
            && (!wrappers.maybe_infinite || others.maybe_infinite)
            && self.value_type.is_subtype_of(&other.value_type)
    }
}

impl From<LeafType> for SlotType {
    fn from(leaf: LeafType) -> Self {
        SlotType::Leaf(leaf)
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
            named: None,
        })
    }

    /// Members `BundleContract::new` already verified through [`Self::new`].
    pub(crate) fn from_verified_members(
        members: Vec<Member>,
        shared_extent: bool,
        named: Option<NamedTable>,
    ) -> Self {
        Self {
            members: members.into(),
            shared_extent,
            named,
        }
    }

    /// It, known as `named`.
    pub fn named(self, named: NamedTable) -> Self {
        Self {
            named: Some(named),
            ..self
        }
    }

    /// The name it is known by, if any.
    pub fn name(&self) -> Option<NamedTable> {
        self.named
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

/// The serialized form, checked by [`LeafType::new`] when read: a single
/// value by default, a function when it lists `parameters`, a `List` when
/// `list` is set - an image is `{value_type: "Color", parameters: [{id:
/// "position", type: "Position2D"}]}`.
#[derive(Serialize, Deserialize)]
struct LeafTypeParts {
    value_type: ValueType,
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
        LeafType::new(parts.value_type, form, parts.wrappers)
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
            value_type: leaf.value_type,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    named: Option<NamedTable>,
}

impl TryFrom<BundleParts> for Bundle {
    type Error = utils::Error;
    fn try_from(parts: BundleParts) -> Result<Self> {
        Ok(Bundle {
            named: parts.named,
            ..Bundle::new(parts.members, parts.shared_extent)?
        })
    }
}

impl From<Bundle> for BundleParts {
    fn from(bundle: Bundle) -> Self {
        Self {
            members: bundle.members.to_vec(),
            shared_extent: bundle.shared_extent,
            named: bundle.named,
        }
    }
}

#[cfg(test)]
mod tests;
