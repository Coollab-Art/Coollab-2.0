use super::{column_of, new_row_id, scene_or_shown, table_at};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, TableAt};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use std::collections::BTreeMap;
use table::{Row, RowId};
use utils::Result;

/// Add a row to a table at `index` (from 0), or last, its cells `cells` by column pin id, each
/// other at its column's start - 0 for a number. Recompiles nothing: the table is read again.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddRow {
    /// The table the Table tab shows when left out.
    #[serde(default)]
    pub table: Option<TableAt>,
    #[serde(default)]
    pub index: Option<usize>,
    #[serde(default)]
    #[schemars(with = "BTreeMap<String, String>")]
    pub cells: BTreeMap<SlotId, String>,
    /// The new row's id, drawn by a caller that goes on to name the row (a widget selecting the
    /// key it added, `new_row_id`); a fresh one when left out.
    #[serde(skip)]
    pub id: Option<RowId>,
}

impl AddRow {
    fn table_or_shown(&self, ctx: &CommandContext) -> Result<TableAt> {
        match &self.table {
            Some(table) => Ok(table.clone()),
            None => scene_or_shown(ctx, None).map(TableAt::Scene),
        }
    }
}

impl Command for AddRow {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let table = self.table_or_shown(ctx)?;
        let count = table_at(ctx.document, &table)?.rows.len();
        let cells = (self.cells.into_iter())
            .map(|(column, text)| Ok((column_of(ctx.document, &table, &column)?.id, text)))
            .collect::<Result<_>>()?;
        let row = Row {
            id: match self.id {
                Some(id) => id,
                None => new_row_id()?,
            },
            cells,
        };
        ctx.apply(Edit::AddRow {
            table,
            row,
            index: self.index.unwrap_or(count),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let table = self.table_or_shown(ctx).and_then(|at| {
            let rows = table_at(ctx.document, &at)?.rows.len();
            for column in self.cells.keys() {
                column_of(ctx.document, &at, column)?;
            }
            Ok((at, rows))
        });
        match (table, self.index) {
            (Ok(_), None) => Availability::Available,
            (Ok((_, rows)), Some(index)) if index <= rows => Availability::Available,
            (Ok((table, rows)), Some(_)) => Availability::unavailable(format!(
                "{table} has {rows} rows: add one at {rows} at most"
            )),
            (Err(error), _) => Availability::from(&error),
        }
    }

    fn display_name(&self) -> String {
        "Add a row".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddRow {
    const RISK: Risk = Risk::Undoable;
}
