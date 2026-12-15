use super::{available_when, switcher, verify_column};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use coollab_formats::GridColumnId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Name a column of a Switcher: what its layers' selections show it as. No name shows its number.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameColumn {
    pub scene: SceneId,
    pub column: GridColumnId,
    #[serde(default)]
    pub name: Option<String>,
}

impl Command for RenameColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        verify_column(switcher(ctx, self.scene)?, self.column)?;
        ctx.apply(Edit::RenameGridColumn {
            scene: self.scene,
            id: self.column,
            name: self.name,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        available_when(
            switcher(ctx, self.scene).and_then(|switcher| verify_column(switcher, self.column)),
        )
    }

    fn display_name(&self) -> String {
        "Rename a column".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RenameColumn {
    const RISK: Risk = Risk::Undoable;
}
