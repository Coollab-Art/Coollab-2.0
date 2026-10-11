use super::RequestedSize;
use crate::command::commands::preview::preview_availability;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::preview_png::GraphPng;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// The previewed node's output rendered at exactly `size`, as a PNG - handed
/// back rather than written to a path: a driver wants to *look* at it, an MCP
/// client shows an image it is handed, and a browser has no filesystem
/// anyway; `render.export_image` writes a file. One extra frame, at the
/// instant the preview shows, so anything that remembers the past, like
/// feedback, steps once more than the user sees; `preview.screenshot` hands
/// back the frame on screen instead.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Image {
    /// In pixels.
    pub size: RequestedSize,
}

impl Command for Image {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let render = GraphPng::Render {
            size: self.size.image_size()?,
            blackboard: ctx.preview.blackboard(),
        };
        Ok(CommandCompletion::Pending(ctx.tasks.spawn(render)?))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        preview_availability(ctx)
    }

    fn display_name(&self) -> String {
        "Render an image".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Image {
    const RISK: Risk = Risk::ReadOnly;
}
