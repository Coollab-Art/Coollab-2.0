//! A table authored in an app: columns and rows, each with an id of its own
//! for as long as it exists, so that two people editing one table merge -
//! one renames a column while the other adds a row. What the editor's
//! document holds, and the tables store is filled from.

use crate::{ColumnDeclaration, CsvCells, TableRows, TableSource};
use runtime::{ColumnId, TableCells, TableId};
use serde::{Deserialize, Serialize};
use slots::{Role, SlotId, TypeKind};
use std::collections::BTreeMap;
use utils::Result;

utils::hex_id!(
    /// Identifies a row of an authored table for as long as it exists,
    /// wherever it is moved.
    RowId,
    "row"
);

/// Its columns and its rows, each in the table's order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct AuthoredTable {
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Column {
    pub id: ColumnId,
    /// What the user calls it. Two columns may share one: each is told apart
    /// when read ([`AuthoredTable::slot_ids`]), never renamed.
    pub name: String,
    #[schemars(with = "String")]
    pub kind: TypeKind,
    #[schemars(with = "Option<serde_json::Value>")]
    pub role: Option<Role>,
    /// Its rank among the columns made in its table, ties broken by id: which
    /// of two columns of one name came second.
    pub created: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Row {
    pub id: RowId,
    /// The cells written, by column, as text: a cell nobody wrote holds its
    /// column's [`initial_cell_text`], and a cell of a column removed since
    /// is ignored.
    pub cells: BTreeMap<ColumnId, String>,
}

/// What a cell nobody wrote holds: a number column's 0, no text otherwise.
pub fn initial_cell_text(kind: TypeKind) -> &'static str {
    match kind {
        TypeKind::Number | TypeKind::Integer => "0",
        _ => "",
    }
}

impl AuthoredTable {
    /// The id of the Table's member each column is, in the columns' order:
    /// its name normalized (`SlotId::normalized_from`), the one made second
    /// of two alike suffixed (`size_2`).
    pub fn slot_ids(&self) -> Vec<SlotId> {
        let mut by_creation: Vec<usize> = (0..self.columns.len()).collect();
        by_creation.sort_by_key(|&index| (self.columns[index].created, self.columns[index].id));
        let names = by_creation
            .iter()
            .map(|&index| self.columns[index].name.as_str());
        let distinct = SlotId::normalized_distinct(names, &[]);
        let mut ids = vec![None; self.columns.len()];
        for (index, id) in by_creation.into_iter().zip(distinct) {
            ids[index] = Some(id);
        }
        ids.into_iter().flatten().collect()
    }

    /// Its schema, as its scene's interface reads it.
    pub fn declarations(&self) -> Vec<ColumnDeclaration> {
        self.columns
            .iter()
            .zip(self.slot_ids())
            .map(|(column, id)| ColumnDeclaration {
                label: (column.name != id.as_str()).then(|| column.name.clone()),
                kind: column.kind,
                role: column.role.clone(),
                id,
            })
            .collect()
    }

    /// Its source as the table format reads it: its schema, its rows read
    /// from the tables store as the table `table`.
    pub fn source<Location>(&self, table: TableId) -> TableSource<Location> {
        TableSource {
            columns: self.declarations(),
            rows: TableRows::Authored {
                table,
                columns: self.columns.iter().map(|column| column.id).collect(),
            },
        }
    }

    /// The column whose member is `id` ([`Self::slot_ids`]).
    pub fn column(&self, id: &SlotId) -> Option<&Column> {
        let index = self.slot_ids().iter().position(|slot_id| slot_id == id)?;
        self.columns.get(index)
    }

    /// The cell of `row` in `column`, written or not.
    pub fn cell<'a>(row: &'a Row, column: &Column) -> &'a str {
        row.cells
            .get(&column.id)
            .map_or(initial_cell_text(column.kind), String::as_str)
    }

    /// What a column made next ranks.
    pub fn next_created(&self) -> u64 {
        self.columns
            .iter()
            .map(|column| column.created + 1)
            .max()
            .unwrap_or(0)
    }

    /// Its cells by column, the ones nobody wrote included: what the tables
    /// store holds.
    pub fn cells(&self) -> TableCells {
        TableCells {
            row_count: self.rows.len(),
            columns: self
                .columns
                .iter()
                .map(|column| {
                    let texts = self
                        .rows
                        .iter()
                        .map(|row| Self::cell(row, column).to_owned())
                        .collect();
                    (column.id, texts)
                })
                .collect(),
        }
    }

    /// The columns `declarations` read from `csv`, under ids `new_id` draws:
    /// each named by its label, or its id, and holding the cells of the CSV
    /// column its id finds (`CsvCells::column_index`). The CSV's other
    /// columns are left out.
    pub fn from_csv(
        csv: &CsvCells,
        declarations: &[ColumnDeclaration],
        mut new_id: impl FnMut() -> Result<u64>,
    ) -> Result<Self> {
        let mut columns = Vec::new();
        let mut indexes = Vec::new();
        for (created, declaration) in (0..).zip(declarations) {
            columns.push(Column {
                id: ColumnId::from_raw(new_id()?),
                name: declaration
                    .label
                    .clone()
                    .unwrap_or_else(|| declaration.id.to_string()),
                kind: declaration.kind,
                role: declaration.role.clone(),
                created,
            });
            indexes.push(csv.column_index(&declaration.id));
        }
        let rows = csv
            .rows()
            .iter()
            .map(|texts| {
                let cells = columns
                    .iter()
                    .zip(&indexes)
                    .filter_map(|(column, index)| Some((column.id, texts.get((*index)?)?.clone())))
                    .collect();
                Ok(Row {
                    id: RowId::from_raw(new_id()?),
                    cells,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { columns, rows })
    }

    /// As a CSV, each column headed by its name.
    pub fn to_csv(&self) -> Result<String> {
        let header = self
            .columns
            .iter()
            .map(|column| column.name.clone())
            .collect();
        let rows = self
            .rows
            .iter()
            .map(|row| {
                self.columns
                    .iter()
                    .map(|column| Self::cell(row, column).to_owned())
                    .collect()
            })
            .collect();
        CsvCells::new(header, rows).to_csv()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(id: u64, name: &str, kind: TypeKind, created: u64) -> Column {
        Column {
            id: ColumnId::from_raw(id),
            name: name.to_owned(),
            kind,
            role: None,
            created,
        }
    }

    fn slot_ids(table: &AuthoredTable) -> Vec<String> {
        table.slot_ids().iter().map(SlotId::to_string).collect()
    }

    /// The column made second gets the suffix, wherever it sits: moving a
    /// column never moves what its pins are called.
    #[test]
    fn two_columns_of_one_name_are_told_apart_by_which_came_second() {
        let table = AuthoredTable {
            columns: vec![
                column(1, "Size", TypeKind::Number, 3),
                column(2, "count", TypeKind::Number, 0),
                column(3, "size", TypeKind::Number, 1),
            ],
            rows: Vec::new(),
        };
        assert_eq!(slot_ids(&table), ["size_2", "count", "size"]);
        let declarations = table.declarations();
        assert_eq!(declarations[0].label.as_deref(), Some("Size"));
        assert_eq!(declarations[2].label, None);
    }

    /// Two peers adding a column at once rank it the same: the ids decide,
    /// the same way on both.
    #[test]
    fn a_tie_in_rank_is_broken_by_id() {
        let table = AuthoredTable {
            columns: vec![
                column(9, "size", TypeKind::Number, 2),
                column(4, "size", TypeKind::Number, 2),
            ],
            rows: Vec::new(),
        };
        assert_eq!(slot_ids(&table), ["size_2", "size"]);
    }

    /// A cell nobody wrote holds its column's start, and one of a column
    /// removed since is left out.
    #[test]
    fn the_cells_hold_every_column_and_no_removed_one() {
        let x = column(1, "x", TypeKind::Number, 0);
        let word = column(2, "word", TypeKind::Text, 1);
        let removed = ColumnId::from_raw(3);
        let table = AuthoredTable {
            columns: vec![x.clone(), word.clone()],
            rows: vec![Row {
                id: RowId::from_raw(1),
                cells: [(word.id, "star".to_owned()), (removed, "9".to_owned())].into(),
            }],
        };
        let cells = table.cells();
        assert_eq!(cells.row_count, 1);
        assert_eq!(cells.columns[&x.id], ["0"]);
        assert_eq!(cells.columns[&word.id], ["star"]);
        assert!(!cells.columns.contains_key(&removed));
    }

    /// An import keeps each column's header as its name, and its cells.
    #[test]
    fn a_csv_becomes_columns_named_by_their_headers() {
        let csv = CsvCells::parse(b"Word Weight,x,X\n1,2,3\n").unwrap();
        let declarations: Vec<ColumnDeclaration> = ["word_weight", "x", "x_2"]
            .into_iter()
            .zip(["Word Weight", "x", "X"])
            .map(|(id, header)| ColumnDeclaration {
                id: SlotId::new(id).unwrap(),
                kind: TypeKind::Number,
                role: None,
                label: (header != id).then(|| header.to_owned()),
            })
            .collect();
        let mut next = 0;
        let table = AuthoredTable::from_csv(&csv, &declarations, || {
            next += 1;
            Ok(next)
        })
        .unwrap();
        assert_eq!(slot_ids(&table), ["word_weight", "x", "x_2"]);
        let cell = |id: &str| {
            let column = table.column(&SlotId::new(id).unwrap()).unwrap();
            AuthoredTable::cell(&table.rows[0], column).to_owned()
        };
        assert_eq!(cell("x_2"), "3");
        assert_eq!(cell("word_weight"), "1");
        assert_eq!(
            CsvCells::parse(table.to_csv().unwrap().as_bytes()).unwrap(),
            csv
        );
    }
}
