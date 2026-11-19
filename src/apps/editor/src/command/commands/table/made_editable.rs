use super::require_csv_table;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use table::AuthoredTable;
use utils::Result;

/// Hold a table's rows in the project as `table`, the cells
/// `table.make_editable` read off the UI thread, so they can be edited. Its
/// file stays as it was, for the other scenes using it. One undo step.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MadeEditable {
    pub scene: SceneId,
    pub table: AuthoredTable,
}

impl Command for MadeEditable {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::MakeTable {
            id: self.scene,
            table: self.table,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_csv_table(ctx, Some(self.scene))
    }

    fn display_name(&self) -> String {
        "Make a table editable".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for MadeEditable {
    const RISK: Risk = Risk::Undoable;
}
