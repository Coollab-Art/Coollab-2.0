use super::require_mappable;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::controllers::LearnTarget;
use crate::document::NodeId;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::SlotId;
use utils::Result;

/// Wait for a control to move, then map it onto a value input of a UiNode
/// nothing is wired into, as `controllers.map` does - the virtual controller's
/// included. `controllers.stop_learning` cancels it; learning another value
/// replaces it.
#[derive(Hash, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Learn {
    pub node: NodeId,
    /// The input's id, as its scene declares it: `own_value` for a Value
    /// UiNode's value or an Input UiNode's default.
    pub slot: SlotId,
}

impl Command for Learn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.controllers.learning = Some(LearnTarget {
            node: self.node,
            slot: self.slot,
        });
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_mappable(ctx, self.node, &self.slot)
    }

    fn display_name(&self) -> String {
        format!("Map a controller to {}", self.slot)
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// It changes what the next control moved does, nothing of the project.
impl StaticRisk for Learn {
    const RISK: Risk = Risk::NonDestructive;
}
