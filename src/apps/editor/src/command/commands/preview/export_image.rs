use super::{
    ReplaceImage, RequestedSize, preview_availability, refuse_existing_file, start_export,
};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandId, Risk, StaticRisk,
};
use crate::files;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Render the preview at `size` and save it as a PNG at `path`, which must not
/// exist yet - `preview.replace_image` is the one that replaces a file. Writes
/// to disk, where `preview.screenshot` hands the image back. A job: answered
/// once the file is written, and listed by `tasks.list` meanwhile.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportImage {
    /// Where the PNG is written.
    pub path: PathBuf,
    /// In pixels; the frame is rendered at exactly this size.
    pub size: RequestedSize,
}

impl Command for ExportImage {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        start_export(ctx, &self.path, self.size, files::create_new_file)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match refuse_existing_file(&self.path, ReplaceImage::ID) {
            Availability::Available => preview_availability(ctx),
            refused => refused,
        }
    }

    fn display_name(&self) -> String {
        "Export the preview as an image".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ExportImage {
    const RISK: Risk = Risk::NonDestructive;
}
