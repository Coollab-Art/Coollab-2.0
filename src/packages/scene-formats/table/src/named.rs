//! The table a UiNode holds of an input taking a named Table (`KeyframeTable<T>`): authored as a
//! table scene's, cell by cell, its columns its type's members, and read from the tables store
//! under an id the input gives it - or, while the store lacks it, as the rows the input declares.

use crate::{AuthoredTable, Column, ColumnAlpha, Row, RowId};
use compiler::ir::HirReadTable;
use runtime::{ColumnId, TableCells, TableId};
use slots::prelude::Value;
use slots::{NamedTable, SlotId, TableRows};
use std::collections::BTreeMap;
use utils::{Clamped, OptionExt, Result, stable_hash, unsupported_error};

/// The id of the column holding the member `member` of a named Table: the same in every table of
/// that name, so what one executable reads is found in any table its UiNode holds.
pub fn named_column_id(member: &SlotId) -> ColumnId {
    ColumnId::from_raw(stable_hash(member.as_str()))
}

impl AuthoredTable {
    /// A table of the named Table `named` holding `rows`, each under an id `new_row_id` draws.
    pub fn of_named(
        named: &NamedTable,
        rows: &TableRows,
        mut new_row_id: impl FnMut() -> Result<RowId>,
    ) -> Result<Self> {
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
        let rows = (rows.rows.iter())
            .map(|cells| {
                let cells = (cells.iter())
                    .map(|(member, value)| {
                        let column = (columns.iter())
                            .find(|column| column.name == member.as_str())
                            .with_internal_context(|| {
                                format!("the {} has no member `{member}`", named.label())
                            })?;
                        Ok((column.id, cell_text(value)?))
                    })
                    .collect::<Result<BTreeMap<_, _>>>()?;
                Ok(Row {
                    id: new_row_id()?,
                    cells,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self { columns, rows })
    }
}

/// The read of the table `table_id`, held of an input taking `named`, reading `absent` while the
/// store lacks it.
pub fn named_table_read(
    table_id: TableId,
    named: &NamedTable,
    absent: &TableRows,
) -> Result<HirReadTable> {
    let table = (named.slot_type()?.as_table())
        .with_internal_context(|| format!("the {} is no Table", named.label()))?;
    let columns: Vec<(ColumnId, String)> = (named.columns()?.into_iter())
        .map(|(id, _, _)| (named_column_id(&id), id.to_string()))
        .collect();
    HirReadTable::new(table_id, table, &columns, absent_cells(named, absent)?)
}

/// `rows` as the tables store holds a table of `named`.
fn absent_cells(named: &NamedTable, rows: &TableRows) -> Result<TableCells> {
    // Never written to a document: its rows need no lasting id.
    let mut next = 0;
    let table = AuthoredTable::of_named(named, rows, || {
        next += 1;
        Ok(RowId::from_raw(next))
    })?;
    table.cells()
}

/// `value` as a cell holds it: a vector's or a colour's components separated by spaces, an option
/// by its index.
fn cell_text(value: &Value) -> Result<String> {
    let joined = |components: &[f64]| {
        (components.iter())
            .map(|component| format!("{component}"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    Ok(match value {
        Value::Number(number) => format!("{}", number.0),
        Value::Integer(integer) => format!("{}", integer.0),
        Value::Vector2(vector) => joined(&vector.0.to_array()),
        Value::Vector3(vector) => joined(&vector.0.to_array()),
        Value::Vector4(vector) => joined(&vector.0.to_array()),
        // A column holds a colour within [0, 1], straight, as a CSV writes it.
        Value::Color(color) => joined(
            &color
                .channels()
                .map(|channel| f64::from(channel.clamped(0.0, 1.0))),
        ),
        Value::Enum(option) => format!(
            "{}",
            option
                .as_int()
                .internal_context("an option set by its label alone")?
        ),
        value => {
            return Err(unsupported_error!(
                "a Table's cell holding a {:?}",
                value.value_type()
            ));
        }
    })
}
