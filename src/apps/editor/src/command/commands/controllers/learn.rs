use super::require_mappable;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::ValueAddress;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Wait for a control to move, then map it onto a value a control can drive, as
/// `controllers.map` does - the virtual controller's included. `controllers.stop_learning`
/// cancels it; learning another value replaces it.
#[derive(Hash, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Learn {
    /// `{"NodeInput": {"node": "1:2", "slot": "radius"}}` for an input of a UiNode nothing is
    /// wired into (`own_value` for a Value UiNode's value or an Input UiNode's default), or
    /// `{"Preview": "Speed" | "Playing"}`, `{"PreviewEvent": "ResetTime"}`.
    pub target: ValueAddress,
}

impl Command for Learn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.controllers.learning = Some(self.target);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_mappable(ctx, &self.target)
    }

    fn display_name(&self) -> String {
        "Map a controller to a value".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// It changes what the next control moved does, nothing of the project.
impl StaticRisk for Learn {
    const RISK: Risk = Risk::NonDestructive;
}
