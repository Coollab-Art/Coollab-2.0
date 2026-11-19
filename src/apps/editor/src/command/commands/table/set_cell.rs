use super::{column_of, require_column, require_row, row_id};
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::Result;

/// Set one cell of a table, as text: a number column's cells are numbers
/// (`1.5`). Recompiles nothing: the table is read again. Consecutive values
/// in the same cell merge into one undo entry, which `EndEntry` with the
/// same key closes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetCell {
    pub scene: SceneId,
    /// From 0.
    pub row: usize,
    /// The column's pin id.
    #[schemars(with = "String")]
    pub column: SlotId,
    pub text: String,
}

impl SetCell {
    pub fn coalesce_key(&self) -> CoalesceKey {
        CoalesceKey::TableCell {
            scene: self.scene,
            row: self.row,
            column: self.column.to_string(),
        }
    }
}

impl Command for SetCell {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let row = row_id(ctx.document, self.scene, self.row)?;
        let column = column_of(ctx.document, self.scene, &self.column)?.id;
        ctx.apply(Edit::SetCell {
            scene: self.scene,
            row,
            column,
            text: Some(self.text),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match require_column(ctx, self.scene, &self.column) {
            Availability::Available => require_row(ctx, self.scene, self.row),
            unavailable => unavailable,
        }
    }

    fn display_name(&self) -> String {
        format!("Set {} of row {}", self.column, self.row)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: self.coalesce_key(),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetCell {
    const RISK: Risk = Risk::Undoable;
}
