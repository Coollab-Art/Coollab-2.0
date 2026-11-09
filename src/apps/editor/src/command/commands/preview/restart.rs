use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Start the preview over, as it was compiled: its feedback trails and its
/// other states emptied, its Time and FrameIndex back to 0. Unlike a
/// recompile, which keeps the states and only resets Time and FrameIndex.
#[derive(Deserialize, JsonSchema)]
pub struct Restart;

impl Command for Restart {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.restart_requested = true;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.preview.has_simulation() {
            Availability::Available
        } else {
            Availability::Unavailable {
                reason: "nothing is compiled yet: the preview restarts once its graph compiles"
                    .to_owned(),
            }
        }
    }

    fn display_name(&self) -> String {
        "Restart the preview".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// It loses the trails, which a running scene draws again; nothing of the
/// project is lost.
impl StaticRisk for Restart {
    const RISK: Risk = Risk::NonDestructive;
}
