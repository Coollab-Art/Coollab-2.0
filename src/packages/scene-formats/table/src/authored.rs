//! A table authored in an app: columns and rows, each with an id of its own
//! for as long as it exists, so that two people editing one table merge -
//! one renames a column while the other adds a row. What the editor's
//! document holds, and the tables store is filled from.

use crate::{ColumnAlpha, ColumnDeclaration, CsvCells, RowsLocation, TableSource, column_type};
use runtime::operations::csv_components;
use runtime::{ColumnId, TableCells, TableId};
use serde::{Deserialize, Serialize};
use slots::{Role, SimpleType, SlotId, TypeKind};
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
    /// A colour's, `Some` once normalized ([`ColumnAlpha::for_kind`]); `None`
    /// for any other kind, and for a colour written without one, read as
    /// opaque.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alpha: Option<ColumnAlpha>,
    #[schemars(with = "Option<serde_json::Value>")]
    pub role: Option<Role>,
    /// Its rank among the columns made in its table, ties broken by id: which
    /// of two columns of one name came second.
    pub creation_rank: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Row {
    pub id: RowId,
    /// The cells written, by column, as text - a vector's or a colour's
    /// components separated by spaces (`0.5 1`): a cell nobody wrote holds
    /// its column's [`Column::initial_cell_text`], and a cell of a column
    /// removed since is ignored.
    pub cells: BTreeMap<ColumnId, String>,
}

impl Column {
    pub fn column_type(&self) -> SimpleType {
        column_type(self.kind, self.alpha)
    }

    /// What a cell nobody wrote holds: 0 for each number, a colour's alpha
    /// 1, no text otherwise. Errs on a kind no column holds.
    pub fn initial_cell_text(&self) -> Result<&'static str> {
        let encoding = self.column_type().column_encoding()?;
        Ok(runtime::operations::initial_cell_text(&encoding))
    }
}

impl AuthoredTable {
    /// The id of the Table's member each column is, in the columns' order:
    /// its name normalized (`SlotId::normalized_from`), the one made second
    /// of two alike suffixed (`size_2`).
    pub fn slot_ids(&self) -> Vec<SlotId> {
        let mut by_creation: Vec<usize> = (0..self.columns.len()).collect();
        by_creation
            .sort_by_key(|&index| (self.columns[index].creation_rank, self.columns[index].id));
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
                alpha: column.alpha,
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
            rows: RowsLocation::Authored {
                table,
                columns: self.columns.iter().map(|column| column.id).collect(),
            },
        }
    }

    /// Each column, by its member's id ([`Self::slot_ids`]).
    pub fn columns_by_slot_id(&self) -> BTreeMap<SlotId, &Column> {
        self.slot_ids().into_iter().zip(&self.columns).collect()
    }

    /// The cell of `row` in `column`, written or not. Errs, for one nobody
    /// wrote, on a kind no column holds.
    pub fn cell<'a>(row: &'a Row, column: &Column) -> Result<&'a str> {
        match row.cells.get(&column.id) {
            Some(text) => Ok(text),
            None => column.initial_cell_text(),
        }
    }

    /// What a column made next ranks.
    pub fn next_creation_rank(&self) -> u64 {
        self.columns
            .iter()
            .map(|column| column.creation_rank + 1)
            .max()
            .unwrap_or(0)
    }

    /// Its cells by column, the ones nobody wrote included: what the tables
    /// store holds. Errs on a column of a kind no column holds.
    pub fn cells(&self) -> Result<TableCells> {
        Ok(TableCells {
            row_count: self.rows.len(),
            columns: self
                .columns
                .iter()
                .map(|column| {
                    let texts = self
                        .rows
                        .iter()
                        .map(|row| Ok(Self::cell(row, column)?.to_owned()))
                        .collect::<Result<_>>()?;
                    Ok((column.id, texts))
                })
                .collect::<Result<_>>()?,
        })
    }

    /// The columns `declarations` read from `csv`, under ids `new_id` draws:
    /// each named by its label, or its id, and holding the cells of the CSV
    /// column its id finds - a vector's or a colour's, of one CSV column per
    /// component, joined by spaces (`CsvCells::component_column_indexes`). The CSV's
    /// other columns are left out.
    pub fn from_csv(
        csv: &CsvCells,
        declarations: &[ColumnDeclaration],
        mut new_id: impl FnMut() -> Result<u64>,
    ) -> Result<Self> {
        let mut columns = Vec::new();
        let mut indexes = Vec::new();
        for (creation_rank, declaration) in (0..).zip(declarations) {
            columns.push(Column {
                id: ColumnId::from_raw(new_id()?),
                name: declaration
                    .label
                    .clone()
                    .unwrap_or_else(|| declaration.id.to_string()),
                kind: declaration.kind,
                alpha: declaration.alpha,
                role: declaration.role.clone(),
                creation_rank,
            });
            indexes
                .push(csv.component_column_indexes(&declaration.id, &declaration.column_type())?);
        }
        let rows = csv
            .rows()
            .iter()
            .map(|texts| {
                let cells = columns
                    .iter()
                    .zip(&indexes)
                    .filter_map(|(column, indexes)| {
                        let parts = indexes
                            .as_ref()?
                            .iter()
                            .map(|&index| texts.get(index).map(String::as_str))
                            .collect::<Option<Vec<_>>>()?;
                        Some((column.id, parts.join(" ")))
                    })
                    .collect();
                Ok(Row {
                    id: RowId::from_raw(new_id()?),
                    cells,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { columns, rows })
    }

    /// As a CSV, each column headed by its name, a vector's or a colour's
    /// as a column per component (`position x`, `position y`), which an
    /// import merges back.
    pub fn to_csv(&self) -> Result<String> {
        let components: Vec<Option<&[&str]>> = self
            .columns
            .iter()
            .map(|column| Ok(csv_components(&column.column_type().column_encoding()?)))
            .collect::<Result<_>>()?;
        let header = self
            .columns
            .iter()
            .zip(&components)
            .flat_map(|(column, components)| match components {
                Some(components) => components
                    .iter()
                    .map(|component| format!("{} {component}", column.name))
                    .collect(),
                None => vec![column.name.clone()],
            })
            .collect();
        let rows = self
            .rows
            .iter()
            .map(|row| {
                let mut texts = Vec::new();
                for (column, components) in self.columns.iter().zip(&components) {
                    let text = Self::cell(row, column)?;
                    match components {
                        Some(components) => {
                            let mut parts = text.split_whitespace();
                            texts.extend(
                                components
                                    .iter()
                                    .map(|_| parts.next().unwrap_or("").to_owned()),
                            );
                        }
                        None => texts.push(text.to_owned()),
                    }
                }
                Ok(texts)
            })
            .collect::<Result<_>>()?;
        CsvCells::new(header, rows).to_csv()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(id: u64, name: &str, kind: TypeKind, creation_rank: u64) -> Column {
        Column {
            id: ColumnId::from_raw(id),
            name: name.to_owned(),
            kind,
            alpha: ColumnAlpha::for_kind(kind, None),
            role: None,
            creation_rank,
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
        let cells = table.cells().unwrap();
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
                label: (header != id).then(|| header.to_owned()),
                ..ColumnDeclaration::new(SlotId::new(id).unwrap(), TypeKind::Number)
            })
            .collect();
        let mut next = 0;
        let table = AuthoredTable::from_csv(&csv, &declarations, || {
            next += 1;
            Ok(next)
        })
        .unwrap();
        assert_eq!(slot_ids(&table), ["word_weight", "x", "x_2"]);
        let columns = table.columns_by_slot_id();
        let cell = |id: &str| {
            let column = columns[&SlotId::new(id).unwrap()];
            AuthoredTable::cell(&table.rows[0], column)
                .unwrap()
                .to_owned()
        };
        assert_eq!(cell("x_2"), "3");
        assert_eq!(cell("word_weight"), "1");
        assert_eq!(
            CsvCells::parse(table.to_csv().unwrap().as_bytes()).unwrap(),
            csv
        );
    }

    fn imported(text: &str) -> AuthoredTable {
        let csv = CsvCells::parse(text.as_bytes()).unwrap();
        let declarations = crate::proposal::propose_columns(text.as_bytes()).unwrap();
        let mut next = 0;
        AuthoredTable::from_csv(&csv, &declarations, || {
            next += 1;
            Ok(next)
        })
        .unwrap()
    }

    /// A vector's components, a CSV column each, are one cell, separated by
    /// spaces; exported, a CSV column each again, which import as before.
    #[test]
    fn a_vector_and_a_colour_round_trip_through_a_csv() {
        let table = imported(
            "name,Position X,Position Y,tint r,tint g,tint b,tint a
star,1,2.5,1,0,0.5,0.25
",
        );
        let columns = table.columns_by_slot_id();
        let position = columns[&SlotId::new("position").unwrap()];
        assert_eq!(position.name, "Position");
        assert_eq!(position.kind, TypeKind::Vector2);
        assert_eq!(
            position.role,
            Some(Role::Element(slots::ElementRole::Position))
        );
        assert_eq!(
            AuthoredTable::cell(&table.rows[0], position).unwrap(),
            "1 2.5"
        );
        let tint = columns[&SlotId::new("tint").unwrap()];
        assert_eq!(tint.alpha, Some(ColumnAlpha::Straight));
        assert_eq!(
            AuthoredTable::cell(&table.rows[0], tint).unwrap(),
            "1 0 0.5 0.25"
        );

        let exported = table.to_csv().unwrap();
        assert_eq!(imported(&exported), table);
        assert_eq!(imported(&exported).to_csv().unwrap(), exported);
    }

    /// Opaque black, not transparent.
    #[test]
    fn a_colour_nobody_wrote_has_an_alpha_of_1() {
        let tint = Column {
            alpha: Some(ColumnAlpha::Straight),
            ..column(1, "tint", TypeKind::SdrColor, 0)
        };
        assert_eq!(tint.initial_cell_text().unwrap(), "0 0 0 1");
    }
}
