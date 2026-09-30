use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use crate::document::{AuthoredNode, Edit, GraphNode, NodeId};
use crate::node_graph::SwitcherCard;
use compiler_frontend::nodeslib::NodeDefinitionId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Add a card to a switcher - the `+` on its row, once a node is picked.
#[derive(Deserialize, JsonSchema)]
pub struct AddCard {
    pub node: NodeId,
    pub definition: NodeDefinitionId,
}

impl Command for AddCard {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let mut switcher = super::switcher_at(ctx, self.node)?.clone();
        switcher
            .cards
            .push(SwitcherCard::new(self.definition, switcher.cards.len()));
        ctx.apply(Edit::SetPayload {
            id: self.node,
            payload: GraphNode::new(ctx.library, AuthoredNode::Switcher(switcher), self.node),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(definition) = ctx.library.find(&self.definition) else {
            return super::missing_definition(&self.definition);
        };
        if !definition.is_scene() {
            return Availability::Unavailable {
                reason: format!(
                    "{} takes an image, so it modifies a scene rather than being one - put it after the switcher instead",
                    self.definition.name
                ),
            };
        }
        super::require_switcher(ctx, self.node)
    }

    fn display_name(&self) -> String {
        format!("Add card {}", self.definition.name)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticMutates for AddCard {
    const MUTATES: Mutates = Mutates::Document;
}
