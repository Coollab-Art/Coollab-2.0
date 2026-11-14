use super::NO_RECORDER;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use benchmark::Trace;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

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
        let recorder = ctx
            .profiler
            .recorder
            .as_ref()
            .internal_context("profiler.start_recording ran without a recorder, which its availability refuses")?;
        let trace = if self.with_trace {
            Trace::Keep
        } else {
            Trace::Skip
        };
        ctx.profiler.command_recording = Some(recorder.start(trace));
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.profiler.recorder.is_none() {
            return Availability::Unavailable {
                reason: NO_RECORDER.to_owned(),
            };
        }
        if ctx.profiler.command_recording.is_some() {
            return Availability::Unavailable {
                reason: "a recording is under way: end it with `profiler.stop_recording` first"
                    .to_owned(),
            };
        }
        Availability::Available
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
