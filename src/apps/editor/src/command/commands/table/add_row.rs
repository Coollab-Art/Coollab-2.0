use super::{new_id, require_table, table_of};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use table::{Row, RowId};
use utils::Result;

/// Add a row to a table, each of its cells at its column's start - 0 for a
/// number - at `at` (from 0), or last. Recompiles nothing: the table is read
/// again.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddRow {
    pub scene: SceneId,
    #[serde(default)]
    pub at: Option<usize>,
}

impl Command for AddRow {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let count = table_of(ctx.document, self.scene)?.rows.len();
        let row = Row {
            id: RowId::from_raw(new_id()?),
            cells: Default::default(),
        };
        ctx.apply(Edit::AddRow {
            scene: self.scene,
            row,
            at: self.at.unwrap_or(count),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(at) = self.at else {
            return require_table(ctx, self.scene);
        };
        match table_of(ctx.document, self.scene) {
            Ok(table) if at <= table.rows.len() => Availability::Available,
            Ok(table) => Availability::Unavailable {
                reason: format!(
                    "table {} has {count} rows: add one at {count} at most",
                    self.scene,
                    count = table.rows.len()
                ),
            },
            Err(error) => Availability::from(&error),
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
