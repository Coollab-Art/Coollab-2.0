use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Refusal,
    Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Render the preview again after the GPU crashed rendering it. A crash pauses the preview,
/// reopening the project included, so a scene too heavy for the GPU does not crash it again and
/// again: lighten the scene, then resume.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Resume;

impl Command for Resume {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        ctx.resume_requested = true;
        ctx.projects.view_changed()?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.preview.is_paused_by_a_gpu_crash() {
            Availability::Available
        } else {
            Availability::Unavailable {
                reason: "the preview is not paused by a GPU crash".to_owned(),
                refusal: Refusal::NothingToDo,
            }
        }
    }

    fn display_name(&self) -> String {
        "Resume the preview after a GPU crash".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// It may crash the GPU again, which pauses the preview again: nothing of the project is lost.
impl StaticRisk for Resume {
    const RISK: Risk = Risk::NonDestructive;
}
