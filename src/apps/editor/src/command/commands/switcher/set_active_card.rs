use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NodeId, input_id};
use crate::node_graph::ACTIVE_SCENE;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, ResultExt};
use values::prelude::{IntValue, Value};

/// Make one of a switcher's cards the active one - a click on the card. Sets
/// the switcher's `active_scene` pin, the way `graph.set_pin_value` would.
#[derive(Deserialize, JsonSchema)]
pub struct SetActiveCard {
    pub node: NodeId,
    pub index: usize,
}

impl Command for SetActiveCard {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let active = ctx
            .document
            .graph()
            .node(self.node)
            .and_then(|node| node.payload.active_card());
        if active == Some(self.index) {
            return Ok(CommandOutput::Nothing.into());
        }
        let index = i64::try_from(self.index).internal_context("a card index beyond i64")?;
        ctx.apply(Edit::SetPinValue {
            id: self.node,
            input: input_id(ACTIVE_SCENE),
            value: Some(Value::Int(IntValue(index))),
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

impl StaticRisk for SetActiveCard {
    const RISK: Risk = Risk::Undoable;
}
