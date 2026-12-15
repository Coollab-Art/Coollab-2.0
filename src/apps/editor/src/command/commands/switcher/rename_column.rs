use super::{available_when, switcher};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, user_error};

/// Name a column of a Switcher: what its layers' selections show it as. No name shows its number.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameColumn {
    pub scene: SceneId,
    /// From 0, the leftmost.
    pub column: usize,
    #[serde(default)]
    pub name: Option<String>,
}

impl Command for RenameColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        verify_column(ctx, self.scene, self.column)?;
        ctx.apply(Edit::RenameColumn {
            scene: self.scene,
            column: self.column,
            name: self.name,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        available_when(verify_column(ctx, self.scene, self.column))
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

fn verify_column(ctx: &CommandContext, scene: SceneId, column: usize) -> Result<()> {
    let count = switcher(ctx, scene)?.column_count();
    if column >= count {
        return Err(user_error!(
            "the Switcher has {count} columns: no column {}",
            column + 1
        ));
    }
    Ok(())
}
