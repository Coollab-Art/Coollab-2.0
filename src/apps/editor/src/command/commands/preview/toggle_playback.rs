use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pause the preview, or play it again. Paused, nothing it shows moves - particles, feedback
/// trails - but an edit still shows, and dragging its time still steps it. Whether it plays is
/// this user's, never the project's: nothing to undo.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TogglePlayback;

impl Command for TogglePlayback {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let playback = &mut ctx.preview.clock_mut().playback;
        playback.playing = !playback.playing;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        "Play or pause the preview".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for TogglePlayback {
    const RISK: Risk = Risk::NonDestructive;
}
