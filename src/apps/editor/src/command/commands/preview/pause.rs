use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Refusal,
    Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pause the preview. Paused, nothing it shows moves - particles, feedback trails - but an edit
/// still shows, and stepping its time forward still steps it. Whether it plays is this user's,
/// never the project's: nothing to undo.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Pause;

impl Command for Pause {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.preview.clock_mut().set_playing(false);
        ctx.projects.view_changed()?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.preview.clock().is_playing() {
            Availability::Available
        } else {
            Availability::Unavailable {
                reason: "the preview is paused already".to_owned(),
                refusal: Refusal::NothingToDo,
            }
        }
    }

    fn display_name(&self) -> String {
        "Pause the preview".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Pause {
    const RISK: Risk = Risk::NonDestructive;
}
