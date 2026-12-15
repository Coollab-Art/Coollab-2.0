use super::{available_when, switcher_of_clip, verify_cell};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, GridCell, NodeId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, user_error};

/// Move a clip to an empty cell of its Switcher, of any layer.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveClip {
    pub clip: NodeId,
    pub to: GridCell,
}

impl Command for MoveClip {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        verify_move(ctx, self.clip, self.to)?;
        ctx.apply(Edit::MoveClip {
            id: self.clip,
            to: self.to,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        available_when(verify_move(ctx, self.clip, self.to))
    }

    fn display_name(&self) -> String {
        "Move a clip".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for MoveClip {
    const RISK: Risk = Risk::Undoable;
}

fn verify_move(ctx: &CommandContext, clip: NodeId, to: GridCell) -> Result<()> {
    let (_, switcher) = switcher_of_clip(ctx, clip)?;
    verify_cell(switcher, to)?;
    if switcher.clips_in(to).any(|held| held != clip) {
        return Err(user_error!("the cell holds another clip")
            .fix("move it to an empty cell, or remove the other clip first"));
    }
    Ok(())
}
