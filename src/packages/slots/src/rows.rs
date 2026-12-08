//! What a scene called on each row of a Table reads of it (a Filter's predicate): each input of
//! the scene taking one value reads the column standing for it, one row at a time. The column is
//! found as a wire into a Bundle finds a member ([`SlotType::matched_leaves`]): by the input's
//! role when it has one, else by its id.

use crate::slot_type::MemberMatch;
use crate::{Form, InputSlotContract, LeafType, Member, SlotId, SlotType};
use utils::{Result, unsupported_error, user_error};

/// Where an input taking one value reads it, one row at a time, in the Table it is called on
/// ([`SlotType::row_source_for`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSource {
    /// The leaf ([`SlotType::leaves`]) of the column the input reads.
    pub column_leaf: usize,
    /// The leaf of the column naming each row (`ElementRole::Id`), when the Table has one: its
    /// rows are told apart by it rather than by their index, so each keeps what it is through a
    /// sort.
    pub element_ids_leaf: Option<usize>,
}

/// An input reading one row at a time of what is passed into it.
#[derive(Clone, PartialEq, Debug)]
pub struct RowRead {
    /// What is passed into it: a Table.
    pub wired: SlotType,
    pub source: RowSource,
}

impl SlotType {
    /// Whether it is rows: a Table, or a column.
    pub fn is_rows(&self) -> bool {
        self.is_table() || self.column_type().is_some()
    }

    /// What the input `input` reads of `self`, a Table, one row at a time
    /// ([`Self::row_source_for`]).
    pub fn row_read_for(&self, input: &InputSlotContract) -> Result<Option<RowRead>> {
        let source = self.row_source_for(&input.as_member(input.slot_type()))?;
        Ok(source.map(|source| RowRead {
            wired: self.clone(),
            source,
        }))
    }

    /// Where the input `input`, taking one value, reads it one row at a time when called on each
    /// row of `self`, a Table: the column standing for the input. `None` where `input` takes no
    /// single value, or `self` is no Table. A user error when no column of the Table stands for
    /// the input, or the column holds values of another type than it takes.
    pub fn row_source_for(&self, input: &Member) -> Result<Option<RowSource>> {
        let Some(wanted) = input
            .slot_type
            .as_leaf()
            .filter(|leaf| *leaf.form() == Form::Value)
        else {
            return Ok(None);
        };
        let Some(table) = self.as_table() else {
            return Ok(None);
        };
        let found = match table.find(input) {
            MemberMatch::Found(found) => found,
            MemberMatch::Missing | MemberMatch::Ambiguous => {
                return Err(no_column_for(input));
            }
        };
        let Some(column) = found.slot_type.column_type() else {
            return Err(no_column_for(input));
        };
        let element = column.clone().in_form(Form::Value);
        if &element != wanted {
            return Err(user_error!(
                "the input '{}' takes a {}, but the column it reads holds {}s",
                input.id,
                SlotType::Leaf(wanted.clone()),
                SlotType::Leaf(element),
            )
            .fix("pick a scene taking the values of the column"));
        }
        Ok(Some(RowSource {
            column_leaf: table.leaf_of(found)?,
            element_ids_leaf: table
                .element_id_column()
                .map(|ids| table.leaf_of(ids))
                .transpose()?,
        }))
    }

    /// The column the output `output` of a scene called on each row gives, one of its values per
    /// row. Unsupported for an image, or any other output of more than one value: a column of
    /// them is undesigned.
    pub fn gathered_into_column(&self, output: &SlotId) -> Result<LeafType> {
        let refused = |what: &str| {
            unsupported_error!(
                "a column of a Table holding {what}, which the output '{output}' of a scene called on each row gives"
            )
            .fix("pick a scene giving single values")
        };
        match self {
            slot_type if slot_type.is_image() => Err(refused("images")),
            SlotType::Leaf(leaf) if *leaf.form() == Form::Value => {
                Ok(leaf.clone().in_form(Form::List))
            }
            SlotType::Leaf(_) | SlotType::Bundle { .. } | SlotType::Function(_) => {
                Err(refused(&format!("values of a {self}")))
            }
        }
    }
}

/// No column of the Table a scene is called on stands for its input `input`: one playing its
/// role where it plays one, never one merely of its name ([`crate::Table::find`]).
fn no_column_for(input: &Member) -> utils::Error {
    let id = &input.id;
    match &input.role {
        Some(role) => user_error!("the Table has no one column playing {role} to read into '{id}'")
            .fix(format!("give the Table one column playing {role}")),
        None => user_error!("the Table has no column '{id}' to read into '{id}'")
            .fix(format!("name one of its columns '{id}'")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ElementRole, Role, Table, ValueType};

    fn member(id: &str, slot_type: SlotType, role: Option<Role>) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type,
            role,
        }
    }

    fn input(id: &str, value_type: ValueType, role: Option<Role>) -> Member {
        member(id, SlotType::single(value_type), role)
    }

    fn column(id: &str, value_type: ValueType, role: Option<Role>) -> Member {
        member(id, SlotType::column_of(value_type), role)
    }

    fn position() -> Option<Role> {
        Some(Role::Element(ElementRole::Position))
    }

    fn table(columns: Vec<Member>) -> SlotType {
        Table::new(columns, vec![]).unwrap().slot_type()
    }

    /// The column of the input's id, its leaf counted among the Table's.
    #[test]
    fn a_table_feeds_an_input_the_column_of_its_id() {
        let rows = table(vec![
            column("name", ValueType::Text, None),
            column("size", ValueType::Number, None),
        ]);
        let source = rows
            .row_source_for(&input("size", ValueType::Number, None))
            .unwrap()
            .unwrap();
        assert_eq!(source.column_leaf, 1);
        assert_eq!(source.element_ids_leaf, None);
    }

    /// The role finds the column whatever its id, as a Bundle member is
    /// found.
    #[test]
    fn a_table_feeds_an_input_the_column_playing_its_role() {
        let rows = table(vec![
            column("size", ValueType::Number, None),
            column("where", ValueType::Vector2, position()),
        ]);
        let source = rows
            .row_source_for(&input("center", ValueType::Vector2, position()))
            .unwrap()
            .unwrap();
        assert_eq!(source.column_leaf, 1);
    }

    #[test]
    fn a_table_with_element_ids_says_where_they_are() {
        let rows = table(vec![
            column("x", ValueType::Number, None),
            column(
                "element_id",
                ValueType::Integer,
                Some(Role::Element(ElementRole::Id)),
            ),
        ]);
        let source = rows
            .row_source_for(&input("x", ValueType::Number, None))
            .unwrap()
            .unwrap();
        assert_eq!(source.element_ids_leaf, Some(1));
    }

    #[test]
    fn a_table_with_no_column_for_the_input_is_refused() {
        let rows = table(vec![column("x", ValueType::Number, None)]);
        assert!(
            rows.row_source_for(&input("size", ValueType::Number, None))
                .is_err()
        );
    }

    /// No conversion runs per row: a column of integers does not feed a
    /// number.
    #[test]
    fn a_column_of_another_type_is_refused() {
        let rows = table(vec![column("size", ValueType::Integer, None)]);
        assert!(
            rows.row_source_for(&input("size", ValueType::Number, None))
                .is_err()
        );
    }

    /// An input taking a Table, or anything but one value, reads no row; and a single value is no
    /// rows.
    #[test]
    fn what_is_no_rows_or_feeds_no_single_value_reads_no_row() {
        let rows = table(vec![column("x", ValueType::Number, None)]);
        let any_table = member(
            "table",
            Table::new(vec![], vec![]).unwrap().slot_type(),
            None,
        );
        assert_eq!(rows.row_source_for(&any_table).unwrap(), None);
        let buffer = member("x", SlotType::column_of(ValueType::Number), None);
        assert_eq!(rows.row_source_for(&buffer).unwrap(), None);
        let single = SlotType::single(ValueType::Number);
        assert_eq!(
            single
                .row_source_for(&input("x", ValueType::Number, None))
                .unwrap(),
            None
        );
    }
}
