//! The table a UiNode holds of an input taking a named Table (`KeyframeTable<T>`): authored as a
//! table scene's, cell by cell, its columns its type's members, and read from the tables store
//! under an id the input gives it, created of the rows the input declares when its UiNode is placed.

use crate::{AuthoredTable, Column, ColumnAlpha, Row, RowId, cell_text};
use compiler::ir::named_column_id;
use runtime::TableCells;
use slots::{NamedTable, TableRows};
use std::collections::BTreeMap;
use utils::{OptionExt, Result};

impl AuthoredTable {
    /// A table of the named Table `named` holding `rows`, the rows a declaration gives, the row
    /// `i` (from 1) under the id `i`: the same whoever makes it, so two people creating the table
    /// of one UiNode at once hold the same rows.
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

/// `rows` as the tables store holds a table of `named`.
pub fn cells_of_rows(named: &NamedTable, rows: &TableRows) -> Result<TableCells> {
    AuthoredTable::of_declared(named, rows)?.cells()
}
