use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Risk, StaticRisk,
};
use crate::document::{Edit, AuthoredId};
use schemars::JsonSchema;
use serde::Deserialize;
use slots::ResolutionScale;
use utils::Result;

/// Render what a node places at a fraction of the scene's resolution: `scale` times the render
/// size, 1 for the full resolution, 0.5 for half (four times fewer pixels to compute), above 1 to
/// supersample. The nodes reading its output read it at full size, upscaled: the user's trade of
/// the node's image for speed.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetResolutionScale {
    pub node: AuthoredId,
    pub scale: ResolutionScale,
}

impl Command for SetResolutionScale {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.apply(Edit::SetResolutionScale {
            id: self.node,
            scale: self.scale,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_scene_node(ctx, self.node)
    }

    fn display_name(&self) -> String {
        "Set the node's resolution scale".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: CoalesceKey::ResolutionScale(self.node),
            idle_timeout: None,
        })
    }
}

impl StaticRisk for SetResolutionScale {
    const RISK: Risk = Risk::Undoable;
}
