use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::performance_report::PerformanceRecording;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Starts recording a performance report: reproduce what is slow, then
/// `profiler.stop_performance_report`. It stops by itself after a while, and
/// opens the bug report it can be sent with.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartPerformanceReport;

impl Command for StartPerformanceReport {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let recording =
            PerformanceRecording::start(&ctx.scope_recordings.recorder, ctx.tasks.now());
        ctx.scope_recordings.performance_recording = Some(recording);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match ctx.scope_recordings.performance_recording {
            Some(_) => Availability::Unavailable {
                reason: "a performance report is already recording".to_owned(),
            },
            None => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        "Record a performance report".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for StartPerformanceReport {
    const RISK: Risk = Risk::NonDestructive;
}
