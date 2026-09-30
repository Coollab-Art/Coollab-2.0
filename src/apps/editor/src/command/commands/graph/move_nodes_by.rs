use super::require_nodes;
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Mutates, StaticMutates,
};
use crate::document::{Edit, NodeId};
use egui::Vec2;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Nudge nodes by an offset - the arrow keys. Fires on every key repeat while
/// held, so the repeats merge into one undo entry; releasing the key sends
/// `EndEntry` with the same key.
#[derive(Deserialize, JsonSchema)]
pub struct MoveNodesBy {
    pub nodes: BTreeSet<NodeId>,
    /// Graph space.
    #[schemars(with = "schema::Xy")]
    pub delta: Vec2,
}

impl MoveNodesBy {
    pub fn coalesce_key(&self) -> CoalesceKey {
        CoalesceKey::NodePositions(self.nodes.clone())
    }
}

impl Command for MoveNodesBy {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        if self.delta == Vec2::ZERO {
            return Ok(CommandOutput::Nothing.into());
        }
        for id in self.nodes {
            let Some(node) = ctx.document.graph().node(id) else {
                continue;
            };
            let to = node.pos + self.delta;
            ctx.apply(Edit::MoveNode { id, to })?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if self.nodes.is_empty() {
            return Availability::Unavailable {
                reason: "no node is selected - click one first".to_owned(),
            };
        }
        require_nodes(ctx, self.nodes.iter())
    }

    fn display_name(&self) -> String {
        "Nudge the selected nodes".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: self.coalesce_key(),
            idle_timeout: None,
        })
    }
}

impl StaticMutates for MoveNodesBy {
    const MUTATES: Mutates = Mutates::Document;
}
