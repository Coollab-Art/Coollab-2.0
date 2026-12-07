use super::{LeafType, Member, SlotType};
use crate::SlotId;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::ops::Range;
use utils::{Result, user_error};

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
            // A scene called as a function: no data, so no leaf.
            SlotType::Function(_) => Split::Bundle {
                members: &[],
                optional: false,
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
