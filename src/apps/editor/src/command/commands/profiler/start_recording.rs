use super::{recorder, require_recorder};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Starts timing every scope - each frame, executed op, task slice and
/// compile phase - until `profiler.stop_recording`, replacing a recording
/// under way. `profiler.scope_timings` reads the statistics so far.
#[derive(Deserialize, JsonSchema)]
pub struct StartRecording {
    /// Also keep every slice, for the trace `profiler.stop_recording` can
    /// write. Costs memory: about a hundred bytes per slice.
    #[serde(default)]
    pub with_trace: bool,
}

impl Command for StartRecording {
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        recorder()?.start(self.with_trace);
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        require_recorder()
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
