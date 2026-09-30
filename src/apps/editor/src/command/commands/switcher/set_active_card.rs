use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use crate::document::{AuthoredNode, Edit, GraphNode, NodeId};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Make one of a switcher's cards the active one - a click on the card.
#[derive(Deserialize, JsonSchema)]
pub struct SetActiveCard {
    pub node: NodeId,
    pub index: usize,
}

impl Command for SetActiveCard {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let switcher = super::switcher_at(ctx, self.node)?;
        if switcher.active_index == self.index {
            return Ok(CommandOutput::Nothing.into());
        }
        let mut switcher = switcher.clone();
        switcher.active_index = self.index;
        ctx.apply(Edit::SetPayload {
            id: self.node,
            payload: GraphNode::new(ctx.library, AuthoredNode::Switcher(switcher), self.node),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match super::switcher_at(ctx, self.node) {
            Ok(switcher) if self.index < switcher.cards.len() => Availability::Available,
            Ok(switcher) => Availability::Unavailable {
                reason: format!(
                    "the switcher has {} cards, so there is no card {}",
                    switcher.cards.len(),
                    self.index
                ),
            },
            // Not a switcher, or gone from the graph.
            Err(_) => super::require_switcher(ctx, self.node),
        }
    }

    fn display_name(&self) -> String {
        format!("Switch to card {}", self.index + 1)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for SetActiveCard {
    const MUTATES: Mutates = Mutates::Document;
}
