use crate::command::{Availability, Coalesce, Command, CommandContext, CommandOutput};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// The preview's last rendered frame, as a PNG. Returned inline rather than
/// written to a path: a driver wants to *look* at the result, an MCP client
/// shows an image it is handed, and a browser has no filesystem anyway.
#[derive(Deserialize, JsonSchema)]
pub struct Screenshot;

impl Command for Screenshot {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandOutput> {
        Ok(CommandOutput::Image(ctx.preview.preview_png()?))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.preview.has_preview() {
            Availability::Available
        } else {
            Availability::Unavailable {
                reason: "nothing has been rendered yet - select a node so the preview has something to show".to_owned(),
            }
        }
    }

    fn display_name(&self) -> String {
        "Screenshot the preview".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}
