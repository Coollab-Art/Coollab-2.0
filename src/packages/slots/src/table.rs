use crate::slot_type::MemberMatch;
use crate::{Bundle, ElementRole, Held, LeafType, Member, Role, SlotType, Stored, ValueType};
use std::ops::Deref;
use utils::{OptionExt, Result, ResultExt, internal_error, unsupported_error, user_error};

/// A Bundle known to be a Table: its columns, buffers sharing one length,
/// and members applying to the whole Table, single values (a sample rate).
/// Built only by [`Table::new`] or checked from a Bundle
/// ([`Table::try_from`]), so what takes one never checks it again.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Table(Bundle);

impl Table {
    /// A Table of `columns` and `table_wide` members. A user error on a
    /// column that is not a buffer, or a table-wide member that is not a
    /// single value.
    pub fn new(columns: Vec<Member>, table_wide: Vec<Member>) -> Result<Self> {
        if let Some(column) = columns
            .iter()
            .find(|column| column.slot_type.column_type().is_none())
        {
            return Err(user_error!(
                "the column `{}` of a Table is not a buffer",
                column.id
            ));
        }
        if let Some(value) = table_wide
            .iter()
            .find(|value| value.slot_type.single_value_type().is_none())
        {
            return Err(user_error!(
                "`{}`, a value of a whole Table, is not a single value",
                value.id
            ));
        }
        Ok(Self(Bundle::new(
            columns.into_iter().chain(table_wide).collect(),
            true,
        )?))
    }

    pub fn slot_type(&self) -> SlotType {
        SlotType::bundle(self.0.clone())
    }

    /// This Table with the members of `added` beside its own: each replacing
    /// its member of the same id, where it is, the others after them, in
    /// order. A user error when the two give two members one archetype part.
    pub fn with_columns_of(&self, added: &Table) -> Result<Table> {
        let replacing = |member: &Member| {
            added
                .members()
                .iter()
                .find(|replacing| replacing.id == member.id)
                .unwrap_or(member)
                .clone()
        };
        let kept = self.members().iter().map(replacing);
        let beside = added
            .members()
            .iter()
            .filter(|member| !self.members().iter().any(|own| own.id == member.id))
            .cloned();
        Ok(Self(Bundle::new(kept.chain(beside).collect(), true)?))
    }

    /// The leaf ([`SlotType::leaves`]) of its member `column`, where a
    /// value of the Table holds it.
    pub fn leaf_of(&self, column: &Member) -> Result<usize> {
        self.leaf_range(&column.id)
            .map(|range| range.start)
            .ok_or_else(|| internal_error!("the member `{}` is no part of its Table", column.id))
    }

    /// The column naming each row: the one playing `ElementRole::Id`. `None`
    /// when it has none, or two play the role.
    pub fn element_id_column(&self) -> Option<&Member> {
        self.column_with_role(ElementRole::Id)
    }

    /// The column playing `role`, never one merely named like it (`position`). `None` when it has
    /// none, or two play the role.
    pub fn column_with_role(&self, role: ElementRole) -> Option<&Member> {
        match self.0.member_playing(&Role::Element(role)) {
            MemberMatch::Found(found) if found.slot_type.column_type().is_some() => Some(found),
            MemberMatch::Found(_) | MemberMatch::Missing | MemberMatch::Ambiguous => None,
        }
    }
}

impl Deref for Table {
    type Target = Bundle;
    fn deref(&self) -> &Bundle {
        &self.0
    }
}

impl From<Table> for Bundle {
    fn from(table: Table) -> Bundle {
        table.0
    }
}

/// A user error on a Bundle whose members share no length, or one that is
/// neither a column nor a single value.
impl TryFrom<Bundle> for Table {
    type Error = utils::Error;
    fn try_from(bundle: Bundle) -> Result<Self> {
        if !bundle.has_shared_extent() {
            return Err(user_error!(
                "a Bundle whose members share no length is no Table"
            ));
        }
        if let Some(member) = (bundle.members().iter()).find(|member| !is_table_member(member)) {
            return Err(user_error!(
                "the member `{}` of a Table is neither a column nor a single value",
                member.id
            ));
        }
        Ok(Self(bundle))
    }
}

fn is_table_member(member: &Member) -> bool {
    member.slot_type.column_type().is_some() || member.slot_type.single_value_type().is_some()
}

impl SlotType {
    /// The Table it is; `None` for any other type, an optional Bundle
    /// included.
    pub fn as_table(&self) -> Option<Table> {
        match self {
            SlotType::Bundle {
                bundle,
                optional: false,
            } if self.is_table() => Some(Table(bundle.clone())),
            SlotType::Bundle { .. } | SlotType::Leaf(_) | SlotType::Function(_) => None,
        }
    }

    /// Whether it is a Table ([`Self::as_table`]), without copying it.
    pub fn is_table(&self) -> bool {
        match self {
            SlotType::Bundle {
                bundle,
                optional: false,
            } => bundle.has_shared_extent() && bundle.members().iter().all(is_table_member),
            SlotType::Bundle { optional: true, .. } | SlotType::Leaf(_) | SlotType::Function(_) => {
                false
            }
        }
    }
}

impl LeafType {
    /// How each value of a Table's column of this type is held, its form
    /// aside: what a CSV is parsed into, a function applied to every row
    /// gathers into, and an authored table stores - its
    /// [`Self::value_storage`], for the ValueTypes a column holds: stored, but
    /// for a text, which sits in no format. Errs on a type a column can't hold yet.
    // TODO(Tables) the ValueTypes a column does not hold yet, which a CSV would
    // need a text spelling of.
    pub fn column_storage(&self) -> Result<Held> {
        match self.value_type() {
            // sRGB in [0, 1], what a CSV's colours usually are: the parser
            // refuses a component outside it.
            ValueType::Color => Ok(Held::Stored(if self.wrappers().with_alpha {
                Stored::SRGB_F64_STRAIGHT
            } else {
                Stored::SRGB_F64_OPAQUE
            })),
            // An option, by its number (`EnumOption::as_int`): what a cell holds, which renaming
            // an option keeps, and what a shader compares it with.
            ValueType::Enum => Ok(Held::Stored(Stored::INTEGER_I64)),
            value_type @ (ValueType::Radiance
            | ValueType::Percentage
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Date
            | ValueType::Event) => Err(unsupported_error!("a Table's column of {value_type:?}")),
            _ => self
                .value_storage()
                .with_context(|| format!("a Table's column of {:?}", self.value_type())),
        }
    }

    /// How the CPU holds one value of this type, whatever its form (`Held::of_cpu_value`).
    /// Errs on a type not supported here yet.
    // TODO(Slots) every ValueType `Held::of_cpu_value` holds, once what asks
    // this (a Table's column, a CSV) supports it.
    pub fn value_storage(&self) -> Result<Held> {
        let value_type = *self.value_type();
        let held = || {
            Held::of_cpu_value(value_type)
                .with_internal_context(|| format!("a value of {value_type:?} is held no way"))
        };
        let encoding = match value_type {
            ValueType::Color | ValueType::Radiance => return held(),
            ValueType::Percentage
            | ValueType::Opacity
            | ValueType::TimePoint
            | ValueType::Duration
            | ValueType::Date
            | ValueType::Number
            | ValueType::Integer
            | ValueType::Text
            | ValueType::Enum
            | ValueType::Bool
            | ValueType::Event
            | ValueType::Vector2
            | ValueType::Vector3
            | ValueType::Vector4
            | ValueType::Direction2D
            | ValueType::Direction3D => held()?,
            value_type => return Err(unsupported_error!("a single value of {value_type:?}")),
        };
        if self.wrappers().with_alpha {
            Err(unsupported_error!(
                "a single value of {:?} with alpha",
                self.value_type()
            ))
        } else {
            Ok(encoding)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SlotId;

    fn member(id: &str, slot_type: SlotType) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type,
            role: None,
        }
    }

    #[test]
    fn a_column_is_found_by_its_role_never_by_a_name_matching_it() {
        let speed = Member {
            role: Some(Role::Element(ElementRole::Velocity)),
            ..member("speed", SlotType::column_of(ValueType::Number))
        };
        let table = Table::new(
            vec![
                speed,
                member("position", SlotType::column_of(ValueType::Number)),
            ],
            Vec::new(),
        )
        .unwrap();
        let found = |role| {
            table
                .column_with_role(role)
                .map(|column| column.id.as_str())
        };
        assert_eq!(found(ElementRole::Velocity), Some("speed"));
        // Named `position`, but playing no role: whoever made the Table
        // gives it the role, or it plays none.
        assert_eq!(found(ElementRole::Position), None);
        assert_eq!(found(ElementRole::Color), None);
    }

    #[test]
    fn only_columns_and_single_values_make_a_table() {
        let column = member("x", SlotType::column_of(ValueType::Number));
        let single = member("rate", SlotType::single(ValueType::Number));
        let image = member("image", SlotType::RADIANCE_IMAGE);
        assert!(Table::new(vec![column.clone()], vec![single.clone()]).is_ok());
        assert!(Table::new(vec![single.clone()], vec![]).is_err());
        assert!(Table::new(vec![column.clone()], vec![column.clone()]).is_err());
        let loose = Bundle::new(vec![column.clone()], false).unwrap();
        assert!(Table::try_from(loose).is_err());
        let images = Bundle::new(vec![image], true).unwrap();
        assert!(Table::try_from(images).is_err());
    }
}
