use super::{require_action_suits, set_action};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::MappingId;
use control::Action;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Set what a controller mapping does: follow the control's position through a
/// range (`Continuous`), or act on each press (`Button`: trigger an Event,
/// toggle or hold a Bool, set a value, step an Enum). A continuous control
/// presses when it goes past its middle. The action must suit the value the
/// mapping was learned for.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetAction {
    pub mapping: MappingId,
    /// `{"Button": "Hold"}`, `{"Button": {"Set": {"Number": 0.5}}}`,
    /// `{"Continuous": {"range": {"Numbers": {"range": {"min": 0, "max": 1}, "step": null}},
    /// "takeover": "Pickup"}}`...
    pub action: Action,
}

impl Command for SetAction {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        set_action(ctx, self.mapping, self.action)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_action_suits(ctx, self.mapping, &self.action)
    }

    fn display_name(&self) -> String {
        "Set what the control does".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SetAction {
    const RISK: Risk = Risk::Undoable;
}
