use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Mutates,
    StaticMutates,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{ImageSize, Result};

/// The preview as a PNG: the last frame it rendered, at the size of its tab,
/// or with `size` a frame rendered for the occasion. Returned inline rather
/// than written to a path: a driver wants to *look* at the result, an MCP
/// client shows an image it is handed, and a browser has no filesystem
/// anyway. Shows the graph's output only - `window.screenshot` shows
/// the UI.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Screenshot {
    /// Render one extra frame at exactly this size, in pixels, so the capture
    /// does not depend on how big the window is. That frame steps anything
    /// that remembers the past, like feedback, once more than the user sees.
    #[serde(default)]
    size: Option<RequestedSize>,
}

#[derive(Deserialize, JsonSchema)]
struct RequestedSize {
    width: u32,
    height: u32,
}

impl Command for Screenshot {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let png = match self.size {
            None => ctx.preview.last_frame_png()?,
            Some(size) => ctx
                .preview
                .render_png(ImageSize::new(size.width, size.height)?)?,
        };
        Ok(CommandOutput::Image(png).into())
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

impl StaticMutates for Screenshot {
    const MUTATES: Mutates = Mutates::Nothing;
}
