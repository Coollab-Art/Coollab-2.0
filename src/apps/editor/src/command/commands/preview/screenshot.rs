use super::preview_availability;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// The preview as a PNG: the last frame it rendered, at the size of its tab,
/// exactly as the user sees it - nothing is rendered for the occasion, so
/// nothing that remembers the past, like feedback, is stepped. Shows the
/// graph's output only - `window.screenshot` shows the UI, and
/// `render.image` renders at a size of the caller's choosing.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Screenshot;

impl Command for Screenshot {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let screenshot = ctx.preview.last_frame()?;
        Ok(CommandCompletion::Pending(ctx.tasks.spawn(screenshot)?))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        preview_availability(ctx)
    }

    fn display_name(&self) -> String {
        "Screenshot the preview".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Screenshot {
    const RISK: Risk = Risk::ReadOnly;
}
