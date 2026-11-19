use super::{edit_rows, require_authored_table, row_count};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Add a row to a table, each of its cells at its column's start - 0 for a
/// number - at `at` (from 0), or last. Rewrites the rows' file, which the
/// table reads again with no recompile.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddRow {
    pub scene: SceneId,
    #[serde(default)]
    pub at: Option<usize>,
}

impl Command for AddRow {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        edit_rows(ctx, self.scene, |cells, columns| {
            let at = self.at.unwrap_or(cells.rows().len());
            cells.insert_row(at, columns)
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(at) = self.at else {
            return require_authored_table(ctx, self.scene);
        };
        match row_count(ctx.document, self.scene) {
            Ok(count) if at <= count => Availability::Available,
            Ok(count) => Availability::Unavailable {
                reason: format!(
                    "table {} has {count} rows: add one at {count} at most",
                    self.scene
                ),
            },
            Err(reason) => Availability::Unavailable { reason },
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
