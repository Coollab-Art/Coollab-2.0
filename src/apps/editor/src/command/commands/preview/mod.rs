pub(in crate::command) mod export_image;
pub(in crate::command) mod last_error;
pub(in crate::command) mod recompile;
pub(in crate::command) mod replace_image;
pub(in crate::command) mod screenshot;

pub use export_image::ExportImage;
pub use last_error::LastError;
pub use recompile::Recompile;
pub use replace_image::ReplaceImage;
pub use screenshot::Screenshot;

use crate::command::{Availability, CommandContext};
use crate::files;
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

/// What every command that never replaces a file answers when `path` exists,
/// naming the command that would.
pub(in crate::command) fn refuse_existing_file(
    path: &Path,
    replace_command_id: &str,
) -> Availability {
    if files::exists(path) {
        Availability::Unavailable {
            reason: format!(
                "'{}' already exists - use `{replace_command_id}` to replace it, or choose another path",
                path.display()
            ),
        }
    } else {
        Availability::Available
    }
}

/// What every command that reads the preview answers before anything has
/// been rendered.
pub(in crate::command) fn preview_availability(ctx: &CommandContext) -> Availability {
    if ctx.preview.has_preview() {
        Availability::Available
    } else {
        Availability::Unavailable {
            reason:
                "nothing has been rendered yet - select a node so the preview has something to show"
                    .to_owned(),
        }
    }
}

/// Renders one frame at `size` and hands the PNG to `write`, which decides
/// whether an existing file may be replaced - two commands rather than a
/// flag, since the risk belongs to the type (`190-Command Risk.md`).
// TODO(Task) on the UI thread, so a large size freezes the editor for a
// moment. As a job: render and read back on the GPU lane, encode on the CPU
// lane, write on the Blocking lane - and a cancel mid-write must delete the
// partial file.
fn export_preview_png(
    ctx: &mut CommandContext,
    path: &Path,
    size: RequestedSize,
    write: fn(&Path, &[u8]) -> Result<()>,
) -> Result<()> {
    let png = ctx.preview.render_png(size.image_size()?)?;
    write(path, &png)
}
