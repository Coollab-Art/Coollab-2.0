//! What feeding a Table, or one of its columns, into an input taking one
//! value means: the input reads it one row at a time, an implicit map. The
//! column it reads is found as a wire into a Bundle finds a member
//! ([`SlotType::matched_leaves`]): by the input's role, else by its id. An
//! input that takes the Table as it is - a generic one, "any Table" - takes
//! it whole.

use crate::slot_type::MemberMatch;
use crate::{Bundle, ElementRole, Member, Role, Shape, SlotType};
use utils::{Result, user_error};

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
            .as_simple()
            .filter(|simple| simple.shape() == Shape::Single)
        else {
            return Ok(None);
        };
        let (column, column_leaf, element_ids_leaf) = match self {
            SlotType::Simple(column) if column.shape() == Shape::Buffer => (column, 0, None),
            SlotType::Simple(_) => return Ok(None),
            SlotType::Bundle { bundle, optional } => {
                if !bundle.has_shared_extent() || *optional {
                    return Ok(None);
                }
                let found = match bundle.find(input) {
                    MemberMatch::Found(found) => found,
                    MemberMatch::Missing | MemberMatch::Ambiguous => {
                        return Err(no_column_for(input));
                    }
                };
                let Some(column) = found.slot_type.column_type() else {
                    return Err(no_column_for(input));
                };
                let leaf = |member: &Member| bundle.leaf_range(&member.id).map(|range| range.start);
                (
                    column,
                    leaf(found).unwrap_or(0),
                    bundle.element_ids().and_then(leaf),
                )
            }
        };
        let element = column.clone().in_shape(Shape::Single);
        if &element != wanted {
            return Err(user_error!(
                "the input '{}' takes a {}, but the column wired into it holds {}s",
                input.id,
                SlotType::Simple(wanted.clone()),
                SlotType::Simple(element),
            )
            .fix("wire a column of the values it takes, or a single value to give every row"));
        }
        Ok(Some(RowSource {
            column_leaf,
            element_ids_leaf,
        }))
    }
}

impl Bundle {
    /// The column naming each row: the one playing `ElementRole::Id`, else
    /// the one of its id, `element_id`. `None` when it has none, or two
    /// play the role.
    pub fn element_ids(&self) -> Option<&Member> {
        let role = ElementRole::Id;
        let wanted = Member {
            id: role.slot_id(),
            slot_type: SlotType::column_of(crate::TypeKind::Integer),
            role: Some(Role::Element(role)),
        };
        match self.find(&wanted) {
            MemberMatch::Found(found) if found.slot_type.column_type().is_some() => Some(found),
            MemberMatch::Found(_) | MemberMatch::Missing | MemberMatch::Ambiguous => None,
        }
    }
}

/// No column of the Table wired into `input` stands for it.
fn no_column_for(input: &Member) -> utils::Error {
    let by_role = match &input.role {
        Some(role) => format!(", nor one playing {role}"),
        None => String::new(),
    };
    user_error!(
        "the Table wired into '{}' has no column '{}'{by_role} to read one row at a time",
        input.id,
        input.id
    )
    .fix(format!(
        "name one of its columns '{}', or wire a single value into it",
        input.id
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SlotId, TypeKind};

    fn member(id: &str, slot_type: SlotType, role: Option<Role>) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type,
            role,
        }
    }

    fn input(id: &str, kind: TypeKind, role: Option<Role>) -> Member {
        member(id, SlotType::single(kind), role)
    }

    fn column(id: &str, kind: TypeKind, role: Option<Role>) -> Member {
        member(id, SlotType::column_of(kind), role)
    }

    fn position() -> Option<Role> {
        Some(Role::Element(ElementRole::Position))
    }

    fn table(columns: Vec<Member>) -> SlotType {
        SlotType::bundle(Bundle::table(columns, vec![]).unwrap())
    }

    /// The column of the input's id, its leaf counted among the Table's.
    #[test]
    fn a_table_feeds_an_input_the_column_of_its_id() {
        let rows = table(vec![
            column("name", TypeKind::Text, None),
            column("size", TypeKind::Number, None),
        ]);
        let source = rows
            .row_source_for(&input("size", TypeKind::Number, None))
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
            column("size", TypeKind::Number, None),
            column("where", TypeKind::Vector2, position()),
        ]);
        let source = rows
            .row_source_for(&input("center", TypeKind::Vector2, position()))
            .unwrap()
            .unwrap();
        assert_eq!(source.column_leaf, 1);
    }

    #[test]
    fn a_table_with_element_ids_says_where_they_are() {
        let rows = table(vec![
            column("x", TypeKind::Number, None),
            column("element_id", TypeKind::Integer, None),
        ]);
        let source = rows
            .row_source_for(&input("x", TypeKind::Number, None))
            .unwrap()
            .unwrap();
        assert_eq!(source.element_ids_leaf, Some(1));
    }

    /// A lone column feeds whatever input takes its values: there is no
    /// other column to choose from.
    #[test]
    fn a_column_feeds_an_input_of_its_values_whatever_its_id() {
        let column = SlotType::column_of(TypeKind::Number);
        let source = column
            .row_source_for(&input("size", TypeKind::Number, None))
            .unwrap()
            .unwrap();
        assert_eq!(source.column_leaf, 0);
        assert!(
            column
                .row_source_for(&input("count", TypeKind::Integer, None))
                .is_err()
        );
    }

    #[test]
    fn a_table_with_no_column_for_the_input_is_refused() {
        let rows = table(vec![column("x", TypeKind::Number, None)]);
        assert!(
            rows.row_source_for(&input("size", TypeKind::Number, None))
                .is_err()
        );
    }

    /// No conversion runs per row: a column of integers does not feed a
    /// number.
    #[test]
    fn a_column_of_another_type_is_refused() {
        let rows = table(vec![column("size", TypeKind::Integer, None)]);
        assert!(
            rows.row_source_for(&input("size", TypeKind::Number, None))
                .is_err()
        );
    }

    /// An input taking a Table, or anything but one value, takes what is
    /// wired whole; and a single value is no rows.
    #[test]
    fn what_is_no_rows_or_feeds_no_single_value_is_taken_whole() {
        let rows = table(vec![column("x", TypeKind::Number, None)]);
        let any_table = member(
            "table",
            SlotType::bundle(Bundle::table(vec![], vec![]).unwrap()),
            None,
        );
        assert_eq!(rows.row_source_for(&any_table).unwrap(), None);
        let buffer = member("x", SlotType::column_of(TypeKind::Number), None);
        assert_eq!(rows.row_source_for(&buffer).unwrap(), None);
        let single = SlotType::single(TypeKind::Number);
        assert_eq!(
            single
                .row_source_for(&input("x", TypeKind::Number, None))
                .unwrap(),
            None
        );
    }
}
