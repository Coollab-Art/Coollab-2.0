use super::{ExportImageAndOverwrite, RequestedSize, start_export};
use crate::command::commands::preview::preview_availability;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandId, Risk, StaticRisk,
};
use crate::preview_png::WriteMode;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Render the previewed node's output at `size` and save it as a PNG at
/// `path`, which must not exist yet - `render.export_image_and_overwrite`
/// replaces a file, and the export fails naming it if one is there. Writes
/// to disk, where `render.image` hands the image back. A job: answered once
/// the file is written, and listed by `tasks.list` meanwhile.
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
        start_export(
            ctx,
            &self.path,
            self.size,
            WriteMode::CreateNew {
                replace_command_id: ExportImageAndOverwrite::ID,
            },
        )
    }

    /// Whether the file exists is the export's to find out, on the Blocking
    /// lane: availability runs on the UI thread, every frame while the
    /// palette is open.
    fn availability(&self, ctx: &CommandContext) -> Availability {
        preview_availability(ctx)
    }

    fn display_name(&self) -> String {
        "Export an image".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ExportImage {
    const RISK: Risk = Risk::NonDestructive;
}
