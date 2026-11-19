use super::{edit_rows, require_column, require_row};
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::Result;

/// Set one cell of a table's rows, as the text its CSV holds: a number
/// column's cells are numbers (`1.5`). Rewrites the rows' file, which the
/// table reads again with no recompile. Consecutive values in the same cell
/// merge into one undo entry, which `EndEntry` with the same key closes.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetCell {
    pub scene: SceneId,
    /// From 0, the header not counted.
    pub row: usize,
    /// The column's id.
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
        edit_rows(ctx, self.scene, |cells, _| {
            cells.set_cell(self.row, &self.column, self.text)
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
