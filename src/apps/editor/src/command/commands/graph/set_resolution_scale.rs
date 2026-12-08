use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext,
    CommandOutput, Risk, StaticRisk,
};
use crate::document::{Edit, NodeId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Render what a node places at a fraction of the scene's resolution: `scale` times the render
/// size, 1 for the full resolution, 0.5 for half (four times fewer pixels to compute), above 1 to
/// supersample. The nodes reading its output read it at full size, upscaled: the user's trade of
/// the node's image for speed.
#[derive(Deserialize, JsonSchema)]
pub struct SetResolutionScale {
    pub node: NodeId,
    /// Greater than 0.
    pub scale: f64,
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
        if self.scale.is_nan() || self.scale <= 0. {
            return Availability::unavailable(format!(
                "a resolution scale of {}: set one above 0",
                self.scale
            ));
        }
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
