use super::require_nodes;
use crate::command::schema;
use crate::command::{
    Availability, Coalesce, CoalesceKey, Command, CommandCompletion, CommandContext, CommandOutput,
    Mutates, StaticMutates,
};
use crate::document::{Edit, NodeId};
use egui_noodle::NodeMove;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Put nodes at new positions. Issued every frame of a drag, so consecutive
/// ones over the same nodes merge into one undo entry; the drag's release
/// sends `EndEntry` with the same key to close it.
#[derive(Deserialize, JsonSchema)]
pub struct MoveNodes {
    #[schemars(with = "Vec<schema::NodeMove>")]
    pub moves: Vec<NodeMove<NodeId>>,
}

impl MoveNodes {
    pub fn coalesce_key(&self) -> CoalesceKey {
        CoalesceKey::NodePositions(self.moves.iter().map(|node_move| node_move.id).collect())
    }
}

impl Command for MoveNodes {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        for node_move in self.moves {
            // Already there: nothing to record.
            if ctx
                .document
                .graph()
                .node(node_move.id)
                .is_some_and(|node| node.pos == node_move.to)
            {
                continue;
            }
            ctx.apply(Edit::MoveNode {
                id: node_move.id,
                to: node_move.to,
            })?;
        }
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_nodes(ctx, self.moves.iter().map(|node_move| &node_move.id))
    }

    fn display_name(&self) -> String {
        match self.moves.len() {
            1 => "Move node".to_owned(),
            count => format!("Move {count} nodes"),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        Some(Coalesce {
            key: self.coalesce_key(),
            idle_timeout: None,
        })
    }
}

impl StaticMutates for MoveNodes {
    const MUTATES: Mutates = Mutates::Document;
}
