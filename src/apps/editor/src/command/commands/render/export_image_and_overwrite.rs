use super::{RequestedSize, start_export};
use crate::command::commands::preview::preview_availability;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::preview_png::WriteMode;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// `render.export_image`, overwriting the file at `path` if there is one. A job: answered once the file is written, and
/// listed by `tasks.list` meanwhile.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportImageAndOverwrite {
    /// Where the PNG is written.
    pub path: PathBuf,
    /// In pixels; the frame is rendered at exactly this size.
    pub size: RequestedSize,
}

impl Command for ExportImageAndOverwrite {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        start_export(ctx, &self.path, self.size, WriteMode::Replace)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        preview_availability(ctx)
    }

    fn display_name(&self) -> String {
        "Export an image, overwriting the file".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ExportImageAndOverwrite {
    const RISK: Risk = Risk::Destructive;
}
