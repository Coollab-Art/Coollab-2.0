use super::{available_when, switcher, verify_column};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use coollab_formats::GridColumnId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, user_error};

/// Remove a column of a Switcher, once it holds no clip.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveColumn {
    pub scene: SceneId,
    pub column: GridColumnId,
}

impl Command for RemoveColumn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        verify_empty(ctx, self.scene, self.column)?;
        ctx.apply(Edit::RemoveGridColumn {
            scene: self.scene,
            id: self.column,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        available_when(verify_empty(ctx, self.scene, self.column))
    }

    fn display_name(&self) -> String {
        "Remove a column".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RemoveColumn {
    const RISK: Risk = Risk::Undoable;
}

/// Errs unless `column` is a column of the Switcher `scene` holding no clip.
fn verify_empty(ctx: &CommandContext, scene: SceneId, column: GridColumnId) -> Result<()> {
    let switcher = switcher(ctx, scene)?;
    verify_column(switcher, column)?;
    if (switcher.clips().values()).any(|clip| clip.cell.column == column) {
        return Err(
            user_error!("the column holds a clip, which removing it would remove")
                .fix("move or remove its clips first"),
        );
    }
    Ok(())
}
