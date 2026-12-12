use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Reset time to 0: start the preview over, as it was compiled - its feedback trails and its
/// other states emptied, its clock back to frame 0 at time 0, playing or paused as it was. Unlike
/// a recompile, which keeps its states and its clock.
#[derive(Default, Deserialize, JsonSchema)]
pub struct ResetTime;

impl Command for ResetTime {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.restart_requested = true;
        ctx.projects.view_changed()?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.preview.has_simulation() {
            Availability::Available
        } else {
            Availability::unavailable(
                "nothing is compiled yet: the preview's time resets once its graph compiles",
            )
        }
    }

    fn display_name(&self) -> String {
        "Reset time to 0".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// It loses the trails, which a running scene draws again; nothing of the
/// project is lost.
impl StaticRisk for ResetTime {
    const RISK: Risk = Risk::NonDestructive;
}
