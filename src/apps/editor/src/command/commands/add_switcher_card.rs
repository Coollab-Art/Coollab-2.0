use schemars::JsonSchema;
use serde::Deserialize;
use crate::command::{Availability, Coalesce, Command, CommandContext, CommandOutput};
use crate::document::{Edit, GraphNode, NodeId};
use crate::node_graph::SwitcherCard;
use compiler_frontend::nodeslib::NodeDefinitionId;
use utils::Result;

/// Add a card to a switcher - the `+` on its row, once a node is picked.
#[derive(Deserialize, JsonSchema)]
pub struct AddSwitcherCard {
    pub node: NodeId,
    pub definition: NodeDefinitionId,
}

impl Command for AddSwitcherCard {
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
        let mut switcher = switcher.clone();
        switcher
            .cards
            .push(SwitcherCard::new(self.definition.name, switcher.cards.len()));
        ctx.apply(Edit::SetPayload {
            id: self.node,
            payload: GraphNode::Switcher(switcher),
        })?;
        Ok(CommandOutput::Nothing)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.library.find(&self.definition).is_none() {
            return Availability::Unavailable {
                reason: format!(
                    "no node named {} in the library - check the file exists under res/Nodes",
                    self.definition.name
                ),
            };
        }
        match ctx
            .document
            .graph()
            .node(self.node)
            .map(|node| &node.payload)
        {
            Some(GraphNode::Switcher(_)) => Availability::Available,
            Some(GraphNode::Classical(_)) => Availability::Unavailable {
                reason: format!("node {} is not a switcher", self.node),
            },
            None => Availability::Unavailable {
                reason: format!("node {} is no longer in the graph", self.node),
            },
        }
    }

    fn display_name(&self) -> String {
        format!("Add card {}", self.definition.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}
