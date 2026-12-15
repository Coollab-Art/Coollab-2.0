use super::{available_when, switcher};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, user_error};

/// Make a Switcher this many columns wide: new ones, unnamed, on the right, or the rightmost
/// removed - only once they hold no clip.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetColumns {
    pub scene: SceneId,
    pub count: usize,
}

impl Command for SetColumns {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        verify_count(ctx, self.scene, self.count)?;
        ctx.apply(Edit::SetColumnCount {
            scene: self.scene,
            count: self.count,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        available_when(verify_count(ctx, self.scene, self.count))
    }

    fn display_name(&self) -> String {
        format!("Make the Switcher {} columns wide", self.count)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetColumns {
    const RISK: Risk = Risk::Undoable;
}

/// Errs when making the Switcher `scene` `count` columns wide would remove a column holding a
/// clip.
fn verify_count(ctx: &CommandContext, scene: SceneId, count: usize) -> Result<()> {
    let switcher = switcher(ctx, scene)?;
    if let Some(clip) = (switcher.clips().values()).find(|clip| clip.cell.column >= count) {
        return Err(user_error!(
            "column {} holds a clip, which removing it would remove",
            clip.cell.column + 1
        )
        .fix("move or remove the clips of the columns to remove first"));
    }
    Ok(())
}
