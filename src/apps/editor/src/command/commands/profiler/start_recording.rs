use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use profiler::Trace;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Starts timing every scope - each frame, executed op, task slice and
/// compile phase - until `profiler.stop_recording`.
/// `profiler.read_scope_timings` reads the statistics so far.
#[derive(Deserialize, JsonSchema)]
pub struct StartRecording {
    /// Also keep every slice, for `profiler.stop_recording_and_write_trace`.
    /// Costs memory: about a hundred bytes per slice.
    #[serde(default)]
    pub with_trace: bool,
}

impl Command for StartRecording {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let recording = ctx
            .scope_recordings
            .recorder
            .start(Trace::keep_if(self.with_trace));
        ctx.scope_recordings.command_recording = Some(recording);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.scope_recordings.command_recording {
            Some(_) => Availability::Unavailable {
                reason: "a recording is under way: end it with `profiler.stop_recording` first"
                    .to_owned(),
            },
            None => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        "Start recording timing scopes".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for StartRecording {
    const RISK: Risk = Risk::NonDestructive;
}
