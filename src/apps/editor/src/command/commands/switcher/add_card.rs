use crate::command::commands::Placing;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredNode, Edit, NodeId};
use crate::node_graph::SwitcherCard;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Add a card to a switcher - the `+` on its row, once a node is picked.
#[derive(Deserialize, JsonSchema)]
pub struct AddCard {
    pub node: NodeId,
    pub placing: Placing,
}

impl Command for AddCard {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = self.placing.scene(ctx)?;
        let mut switcher = super::switcher_at(ctx, self.node)?.clone();
        switcher
            .cards
            .push(SwitcherCard::new(scene, switcher.cards.len()));
        ctx.apply(Edit::SetAuthored {
            id: self.node,
            authored: AuthoredNode::Switcher(switcher),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let Some(definition) = self.placing.definition(ctx) else {
            return self.placing.require(ctx);
        };
        if !definition.is_generator() {
            return Availability::Unavailable {
                reason: format!(
                    "{} takes an image, so it modifies one rather than generating one - put it after the switcher instead",
                    self.placing.name()
                ),
            };
        }
        super::require_switcher(ctx, self.node)
    }

    fn display_name(&self) -> String {
        format!("Add card {}", self.placing.name())
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddCard {
    const RISK: Risk = Risk::Undoable;
}
