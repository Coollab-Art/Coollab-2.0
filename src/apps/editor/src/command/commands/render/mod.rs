//! The `render.*` group: the previewed node's output rendered at a size of
//! the caller's choosing, handed back as a PNG or written to a file - each a
//! task, off the UI thread (`preview_png.rs`).

pub(in crate::command) mod export_image;
pub(in crate::command) mod export_image_and_overwrite;
pub(in crate::command) mod image;

pub use export_image::ExportImage;
pub use export_image_and_overwrite::ExportImageAndOverwrite;
pub use image::Image;

use crate::command::CommandCompletion;
use crate::command::CommandContext;
use crate::preview_png::{ExportPng, WriteMode};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::Path;
use utils::{ImageSize, Result};

/// A size in pixels, as a caller writes it.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
pub struct RequestedSize {
    pub width: u32,
    pub height: u32,
}

impl RequestedSize {
    pub fn image_size(self) -> Result<ImageSize> {
        ImageSize::new(self.width, self.height)
    }
}

impl From<ImageSize> for RequestedSize {
    fn from(size: ImageSize) -> Self {
        Self {
            width: size.width(),
            height: size.height(),
        }
    }
}

/// Starts the job that renders one frame at `size` and writes it as `mode`
/// says. Answered once the file is written.
fn start_export(
    ctx: &mut CommandContext,
    path: &Path,
    size: RequestedSize,
    mode: WriteMode,
) -> Result<CommandCompletion> {
    let handle = ctx.tasks.spawn(ExportPng::new(
        path.to_owned(),
        size.image_size()?,
        ctx.preview.blackboard(),
        mode,
    ))?;
    Ok(CommandCompletion::Pending(handle))
}
