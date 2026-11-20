//! Which rows of several tables go together: by their element ids when each
//! table has them, else by their index. The one rule a UiNode applied to
//! every row (`OpForEachRow`) and Add columns (`OpPairRows`) share.

use crate::prelude::*;
use std::collections::HashMap;

/// The rows of one table: how many, and what tells each apart.
pub(super) struct RowIdentities {
    count: usize,
    /// One per row, `None` when the table has no element ids.
    ids: Option<Vec<Key>>,
}

impl RowIdentities {
    /// `count` rows, each told apart by its element id in `element_ids`
    /// when the table has them. A user error when two rows share one,
    /// naming the table by what it is wired into.
    pub(super) fn identified(
        count: usize,
        element_ids: Option<&BufferData>,
        wired_into: &str,
    ) -> Result<Self> {
        let Some(element_ids) = element_ids else {
            return Ok(RowIdentities { count, ids: None });
        };
        let mut ids = Vec::with_capacity(element_ids.len());
        let mut seen = HashMap::with_capacity(element_ids.len());
        for row in 0..element_ids.len() {
            let id = Key::of(&element_ids.element_value(row)?);
            if let Some(first) = seen.insert(id, row) {
                return Err(user_error!(
                    "rows {first} and {row} of the table wired into '{wired_into}' have the same element id"
                )
                .fix("give each row an element id of its own"));
            }
            ids.push(id);
        }
        Ok(RowIdentities {
            count,
            ids: Some(ids),
        })
    }

    /// What tells `row` apart from the table's other rows.
    pub(super) fn identity(&self, row: usize) -> Result<Key> {
        match &self.ids {
            Some(ids) => ids.get(row).copied().with_internal_context(|| {
                format!("row {row} of a table of {} element ids", ids.len())
            }),
            None => Ok(Key::of(&row)),
        }
    }
}

/// The rows that go together, each as its row in every table of `tables`:
/// the first table's, in order, each paired with the row of the same
/// element id in the others - one missing from any of them is left out -
/// or, when a table has no element ids, with the row at its index, every
/// table then counting as many rows. `wired_into` names each table, for a
/// user error on two counts that differ.
pub(super) fn paired_rows(
    tables: &[RowIdentities],
    wired_into: &[&str],
) -> Result<Vec<Vec<usize>>> {
    let Some(first) = tables.first() else {
        return Err(internal_error!("the rows of no table are paired"));
    };
    let all_ids: Option<Vec<&Vec<Key>>> = tables.iter().map(|table| table.ids.as_ref()).collect();
    match all_ids {
        Some(ids) if tables.len() > 1 => {
            let rows_by_id: Vec<HashMap<Key, usize>> = ids
                .iter()
                .map(|ids| ids.iter().enumerate().map(|(row, id)| (*id, row)).collect())
                .collect();
            Ok(ids
                .first()
                .into_iter()
                .flat_map(|first_ids| first_ids.iter())
                .filter_map(|id| {
                    rows_by_id
                        .iter()
                        .map(|rows| rows.get(id).copied())
                        .collect()
                })
                .collect())
        }
        Some(_) | None => {
            if let Some((index, other)) = tables
                .iter()
                .enumerate()
                .find(|(_, table)| table.count != first.count)
            {
                let name = |table: usize| wired_into.get(table).copied().unwrap_or("?");
                return Err(user_error!(
                    "the tables wired into '{}' and '{}' have {} and {} rows, which cannot be paired",
                    name(0),
                    name(index),
                    first.count,
                    other.count
                )
                .fix("wire tables of as many rows, or give each an element_id column to pair their rows by"));
            }
            Ok((0..first.count)
                .map(|row| vec![row; tables.len()])
                .collect())
        }
    }
}

/// The column `data` holds: what rows are read and paired out of.
pub(super) fn resolved_column(data: Data) -> Result<BufferData> {
    match data {
        Data::Buffer(column) => Ok(column),
        other => Err(internal_error!(
            "rows are read out of a {}, not a column",
            <&str>::from(&other)
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(ids: &[i64]) -> BufferData {
        BufferData::from_cpu(Key::of(&ids), ids.to_vec())
    }

    /// By element id, in the first table's order, a row missing from the
    /// second left out.
    #[test]
    fn rows_with_element_ids_are_paired_by_them() {
        let first = RowIdentities::identified(3, Some(&ids(&[7, 8, 9])), "first").unwrap();
        let second = RowIdentities::identified(2, Some(&ids(&[9, 7])), "second").unwrap();
        assert_eq!(
            paired_rows(&[first, second], &["first", "second"]).unwrap(),
            [vec![0, 1], vec![2, 0]]
        );
    }

    /// With no element ids to pair them by, two counts that differ cannot
    /// be paired: the user's to fix.
    #[test]
    fn rows_without_element_ids_are_paired_by_index_if_the_counts_agree() {
        let paired = paired_rows(
            &[
                RowIdentities::identified(2, None, "a").unwrap(),
                RowIdentities::identified(2, None, "b").unwrap(),
            ],
            &["a", "b"],
        );
        assert_eq!(paired.unwrap(), [vec![0, 0], vec![1, 1]]);
        let mismatched = paired_rows(
            &[
                RowIdentities::identified(2, None, "a").unwrap(),
                RowIdentities::identified(3, None, "b").unwrap(),
            ],
            &["a", "b"],
        );
        assert_eq!(mismatched.unwrap_err().kind(), utils::ErrorKind::User);
    }

    #[test]
    fn two_rows_of_one_element_id_are_refused() {
        assert!(RowIdentities::identified(2, Some(&ids(&[4, 4])), "table").is_err());
    }
}
