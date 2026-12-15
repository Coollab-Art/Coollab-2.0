use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredId, Edit};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Render what a node places at half its current resolution scale: a quarter of the pixels to
/// compute. What the slow-preview status offers for its costliest node.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HalveResolutionScale {
    pub node: AuthoredId,
}

impl Command for HalveResolutionScale {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scale = (ctx.document.node(self.node))
            .internal_context("the node to halve the resolution of is gone")?
            .payload
            .quality()
            .resolution_scale
            .halved()?;
        ctx.apply(Edit::SetResolutionScale {
            id: self.node,
            scale,
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_scene_node(ctx, self.node)
    }

    fn display_name(&self) -> String {
        "Halve the node's resolution".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for HalveResolutionScale {
    const RISK: Risk = Risk::Undoable;
}
