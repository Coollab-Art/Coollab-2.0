use crate::command::commands::scene::update_from_origin;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Bring what a node runs to its newer version - a library entry, or a file it was imported
/// from, or a default function its unwired inputs place - for every node running it, in one
/// step.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateAllNodes {
    pub node: NodeId,
}

impl Command for UpdateAllNodes {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        // What the UiNode places last: updated after the defaults it places, it finds their
        // copies at the new version, rather than copying them again.
        let outdated = (ctx.document).outdated_entries_used_by(self.node, &ctx.origins.updates);
        for scene in outdated.into_iter().rev() {
            update_from_origin(ctx, scene)?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.document.node(self.node).is_none() {
            return super::require_nodes(ctx, [&self.node]);
        }
        let outdated = (ctx.document).outdated_entries_used_by(self.node, &ctx.origins.updates);
        if outdated.is_empty() {
            Availability::unavailable(format!(
                "node {} runs the newest version of everything it came from",
                self.node
            ))
        } else {
            Availability::Available
        }
    }

    fn display_name(&self) -> String {
        "Update all nodes running what this one runs".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for UpdateAllNodes {
    const RISK: Risk = Risk::Undoable;
}
