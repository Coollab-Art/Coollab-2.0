use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Refusal,
    Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Play the paused preview again, from where it was paused. Whether it plays is this user's,
/// never the project's: nothing to undo.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Play;

impl Command for Play {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.preview.clock_mut().set_playing(true);
        ctx.projects.view_changed()?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.preview.clock().is_playing() {
            Availability::Unavailable {
                reason: "the preview is playing already".to_owned(),
                refusal: Refusal::NothingToDo,
            }
        } else {
            Availability::Available
        }
    }

    fn display_name(&self) -> String {
        "Play the preview".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Play {
    const RISK: Risk = Risk::NonDestructive;
}
