//! The table a UiNode holds of an input taking a named Table (`KeyframeTable<T>`): authored as a
//! table scene's, cell by cell, its columns its type's members, and read from the tables store
//! under an id the input gives it - or, while the store lacks it, as the rows the input declares.

use crate::{AuthoredTable, Column, ColumnAlpha, Row, RowId, cell_text};
use compiler::ir::HirReadTable;
use runtime::{ColumnId, TableCells, TableCellsSource};
use slots::{NamedTable, SlotId, TableRows};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, stable_hash};

/// The id of the column holding the member `member` of a named Table: the same in every table of
/// that name, so what one executable reads is found in any table its UiNode holds.
pub fn named_column_id(member: &SlotId) -> ColumnId {
    ColumnId::from_raw(stable_hash(member.as_str()))
}

impl AuthoredTable {
    /// A table of the named Table `named` holding `rows`, the rows a declaration gives, the row
    /// `i` (from 1) under the id `i`: the same whatever reads them, so a row keeps its id once a
    /// UiNode holds them, and two people holding them at once hold the same rows.
    pub fn of_declared(named: &NamedTable, rows: &TableRows) -> Result<Self> {
        let columns: Vec<Column> = (named.columns()?.into_iter().enumerate())
            .map(|(rank, (id, leaf, _))| Column {
                id: named_column_id(&id),
                name: id.to_string(),
                value_type: *leaf.value_type(),
                alpha: ColumnAlpha::for_value_type(
                    *leaf.value_type(),
                    leaf.wrappers().with_alpha.then_some(ColumnAlpha::Straight),
                ),
                // Its members play no role: the code reading it names them.
                role: None,
                creation_rank: rank as u64,
            })
            .collect();
        let rows = (rows.rows.iter().zip(1..))
            .map(|(cells, id)| {
                let cells = (cells.iter())
                    .map(|(member, value)| {
                        let column = (columns.iter())
                            .find(|column| column.name == member.as_str())
                            .with_internal_context(|| {
                                format!("the {} has no member `{member}`", named.label())
                            })?;
                        let encoding = column.column_type().column_storage()?.encoding();
                        Ok((column.id, cell_text(value, &encoding)?))
                    })
                    .collect::<Result<BTreeMap<_, _>>>()?;
                Ok(Row {
                    id: RowId::from_raw(id),
                    cells,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { columns, rows })
    }
}

/// The read of the table of `source`, of an input taking `named`.
pub fn named_table_read(source: TableCellsSource, named: &NamedTable) -> Result<HirReadTable> {
    let table = (named.slot_type()?.as_table())
        .with_internal_context(|| format!("the {} is no Table", named.label()))?;
    let columns: Vec<(ColumnId, String)> = (named.columns()?.into_iter())
        .map(|(id, _, _)| (named_column_id(&id), id.to_string()))
        .collect();
    HirReadTable::new(source, table, &columns)
}

/// `rows` as the tables store holds a table of `named`.
pub fn cells_of_rows(named: &NamedTable, rows: &TableRows) -> Result<TableCells> {
    AuthoredTable::of_declared(named, rows)?.cells()
}
