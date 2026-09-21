use schemars::JsonSchema;
use serde::Deserialize;
use crate::command::{Availability, Coalesce, Command, CommandContext, CommandOutput};
use crate::document::{Edit, GraphNode, NodeId};
use utils::Result;

/// Make one of a switcher's cards the active one - a click on the card.
#[derive(Deserialize, JsonSchema)]
pub struct SetSwitcherActiveCard {
    pub node: NodeId,
    pub index: usize,
}

impl Command for SetSwitcherActiveCard {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandOutput> {
        let Some(GraphNode::Switcher(switcher)) = ctx
            .document
            .graph()
            .node(self.node)
            .map(|node| &node.payload)
        else {
            // `availability` refuses this; reaching it means it was skipped.
            return Err(utils::internal!("node {} is not a switcher", self.node));
        };
        if switcher.active_index == self.index {
            return Ok(CommandOutput::Nothing);
        }
        let mut switcher = switcher.clone();
        switcher.active_index = self.index;
        ctx.apply(Edit::SetPayload {
            id: self.node,
            payload: GraphNode::Switcher(switcher),
        })?;
        Ok(CommandOutput::Nothing)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx
            .document
            .graph()
            .node(self.node)
            .map(|node| &node.payload)
        {
            Some(GraphNode::Switcher(switcher)) if self.index < switcher.cards.len() => {
                Availability::Available
            }
            Some(GraphNode::Switcher(switcher)) => Availability::Unavailable {
                reason: format!(
                    "the switcher has {} cards, so there is no card {}",
                    switcher.cards.len(),
                    self.index
                ),
            },
            Some(GraphNode::Classical(_)) => Availability::Unavailable {
                reason: format!("node {} is not a switcher", self.node),
            },
            None => Availability::Unavailable {
                reason: format!("node {} is no longer in the graph", self.node),
            },
        }
    }

    fn display_name(&self) -> String {
        format!("Switch to card {}", self.index + 1)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}
