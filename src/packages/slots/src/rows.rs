//! What feeding a Table, or one of its columns, into an input taking one
//! value means: the input reads it one row at a time, an implicit map. The
//! column it reads is found as a wire into a Bundle finds a member
//! ([`SlotType::matched_leaves`]): by the input's role when it has one, else by its id. An
//! input that takes the Table as it is - a generic one, "any Table" - takes
//! it whole.

use crate::slot_type::MemberMatch;
use crate::{Form, LeafType, Member, SlotId, SlotType};
use utils::{Result, unsupported_error, user_error};

/// Where an input taking one value reads it, one row at a time, in what is
/// wired into it ([`SlotType::row_source_for`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSource {
    /// The leaf ([`SlotType::leaves`]) of the column the input reads.
    pub column_leaf: usize,
    /// The leaf of the column naming each row (`ElementRole::Id`), when what
    /// is wired has one: its rows are told apart by it rather than by their
    /// index, so each keeps what it is through a sort.
    pub element_ids_leaf: Option<usize>,
}

impl SlotType {
    /// Where the input `input`, taking one value, reads it one row at a
    /// time when `self` is wired into it: `self` itself when it is a column,
    /// else the column of the Table `self` is standing for the input. `None`
    /// for a wire the input takes whole: `input` takes no single value, or
    /// `self` is neither a column nor a Table. A user error when no column
    /// of the Table stands for the input, or the column holds values of
    /// another type than it takes.
    pub fn row_source_for(&self, input: &Member) -> Result<Option<RowSource>> {
        let Some(wanted) = input
            .slot_type
            .as_leaf()
            .filter(|leaf| *leaf.form() == Form::Value)
        else {
            return Ok(None);
        };
        let (column, column_leaf, element_ids_leaf) = match self {
            SlotType::Leaf(_) => match self.column_type() {
                Some(column) => (column.clone(), 0, None),
                None => return Ok(None),
            },
            SlotType::Function(_) => return Ok(None),
            SlotType::Bundle { .. } => {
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
                (
                    column.clone(),
                    table.leaf_of(found)?,
                    table
                        .element_id_column()
                        .map(|ids| table.leaf_of(ids))
                        .transpose()?,
                )
            }
        };
        let element = column.in_form(Form::Value);
        if &element != wanted {
            return Err(user_error!(
                "the input '{}' takes a {}, but the column wired into it holds {}s",
                input.id,
                SlotType::Leaf(wanted.clone()),
                SlotType::Leaf(element),
            )
            .fix("wire a column of the values it takes, or a single value to give every row"));
        }
        Ok(Some(RowSource {
            column_leaf,
            element_ids_leaf,
        }))
    }

    /// The column the output `output` of a scene applied to every row gives,
    /// one of its values per row. Unsupported for an image, or any other
    /// output of more than one value: a column of them is undesigned.
    pub fn gathered_into_column(&self, output: &SlotId) -> Result<LeafType> {
        let refused = |what: &str| {
            unsupported_error!(
                "a column of a Table holding {what}, which the output '{output}' of a scene applied to every row gives"
            )
            .fix("wire single values into it instead of a table")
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

/// No column of the Table wired into `input` stands for it: one playing its role where it plays
/// one, never one merely of its name ([`crate::Table::find`]).
fn no_column_for(input: &Member) -> utils::Error {
    let id = &input.id;
    match &input.role {
        Some(role) => user_error!(
            "the Table wired into '{id}' has no one column playing {role} to read one row at a time"
        )
        .fix(format!(
            "wire a Table with one column playing {role}, or a single value into it"
        )),
        None => user_error!(
            "the Table wired into '{id}' has no column '{id}' to read one row at a time"
        )
        .fix(format!(
            "name one of its columns '{id}', or wire a single value into it"
        )),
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

    /// A lone column feeds whatever input takes its values: there is no
    /// other column to choose from.
    #[test]
    fn a_column_feeds_an_input_of_its_values_whatever_its_id() {
        let column = SlotType::column_of(ValueType::Number);
        let source = column
            .row_source_for(&input("size", ValueType::Number, None))
            .unwrap()
            .unwrap();
        assert_eq!(source.column_leaf, 0);
        assert!(
            column
                .row_source_for(&input("count", ValueType::Integer, None))
                .is_err()
        );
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

    /// An input taking a Table, or anything but one value, takes what is
    /// wired whole; and a single value is no rows.
    #[test]
    fn what_is_no_rows_or_feeds_no_single_value_is_taken_whole() {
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
