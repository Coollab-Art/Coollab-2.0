use super::require_mappable;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::controllers::Learning;
use crate::document::ValueAddress;
use control::Action;
use schemars::JsonSchema;
use serde::Deserialize;
use std::hash::{Hash, Hasher};
use utils::Result;

/// Wait for a control to move, then map it onto a value a control can drive, as
/// `controllers.map` does - the virtual controller's included. `controllers.stop_learning`
/// cancels it; learning another value replaces it.
#[derive(Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Learn {
    /// `{"Input": {"holder": "1:2", "slot": "radius"}}` (a layer's holder `{"layer": "1:2"}`) for an input of a UiNode nothing is
    /// wired into (`own_value` for a Value UiNode's value or an Input UiNode's default), or
    /// `{"Preview": "Speed" | "Playing"}`, `{"PreviewEvent": "ResetTime"}`.
    pub target: ValueAddress,
    /// What the control does, `{"Button": {"Set": ...}}`; learned from the value when none is
    /// given, as `controllers.map` does.
    #[serde(default)]
    pub action: Option<Action>,
}

impl Command for Learn {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.controllers.learning = Some(Learning {
            target: self.target,
            action: self.action,
        });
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

/// By the action's JSON: an `Action` holds floats, so it has no `Hash` of its own.
impl Hash for Learn {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.target.hash(state);
        serde_json::to_string(&self.action).ok().hash(state);
    }
}

/// It changes what the next control moved does, nothing of the project.
impl StaticRisk for Learn {
    const RISK: Risk = Risk::NonDestructive;
}
