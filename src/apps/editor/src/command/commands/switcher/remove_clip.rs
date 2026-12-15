use super::{available_when, switcher_of_clip};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Remove a clip from its Switcher, with what is nested in it and the controller mappings onto
/// them. Its cell is empty after.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemoveClip {
    pub clip: NodeId,
}

impl Command for RemoveClip {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        switcher_of_clip(ctx, self.clip)?;
        ctx.apply(Edit::RemoveClip(self.clip))?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        available_when(switcher_of_clip(ctx, self.clip).map(|_| ()))
    }

    fn display_name(&self) -> String {
        "Remove a clip".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for RemoveClip {
    const RISK: Risk = Risk::Undoable;
}
