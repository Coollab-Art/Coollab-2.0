use super::{RequestedSize, export_preview_png, preview_availability};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::files;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Render the preview at `size` and save it as a PNG at `path`, replacing the
/// file there if there is one. `preview.export_image` is the same without
/// ever replacing anything.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReplaceImage {
    /// Where the PNG is written.
    pub path: PathBuf,
    /// In pixels; the frame is rendered at exactly this size.
    pub size: RequestedSize,
}

impl Command for ReplaceImage {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        export_preview_png(ctx, &self.path, self.size, files::write_file)?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        preview_availability(ctx)
    }

    fn display_name(&self) -> String {
        "Export the preview as an image, replacing the file".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ReplaceImage {
    const RISK: Risk = Risk::Destructive;
}
