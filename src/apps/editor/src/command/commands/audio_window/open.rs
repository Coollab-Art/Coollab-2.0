use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Open the Audio window: the audio input device heard, picked among those plugged in, and its level.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Open;

impl Command for Open {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.controllers.audio_window_open = true;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.controllers.audio_window_open {
            return Availability::nothing_to_do("The Audio window is already open");
        }
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Open the Audio window".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Open {
    const RISK: Risk = Risk::NonDestructive;
}
