use crate::command::commands::ensure_copy;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredNode, Edit, NodeId};
use crate::node_graph::SwitcherCard;
use compiler_frontend::scene_library::LibraryEntryId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Add a card to a switcher - the `+` on its row, once a node is picked.
#[derive(Deserialize, JsonSchema)]
pub struct AddCard {
    pub node: NodeId,
    pub definition: LibraryEntryId,
}

impl Command for AddCard {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = ensure_copy(ctx, &self.definition)?;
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
        let Some(entry) = ctx.library.find(&self.definition) else {
            return super::missing_definition(&self.definition);
        };
        if !entry.definition.is_scene() {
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

impl StaticRisk for AddCard {
    const RISK: Risk = Risk::Undoable;
}
