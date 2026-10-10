//! Exporting the preview as an image file, as a job: what
//! `preview.export_image` and `preview.replace_image` start.

use crate::command::CommandOutput;
use crate::preview::encode_png;
use runtime::Runtime;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tasks::{
    Family, HandleDrop, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, Visibility,
};
use utils::{ImageSize, Result};
use variables::prelude::Blackboard;

/// Exports one frame of the preview as a PNG file: rendered on the Gpu lane,
/// read back as a future, encoded on the Cpu lane, written on the Blocking
/// lane. A cancel loses nothing on disk: the file is written in one atomic
/// step from a finished PNG.
pub struct ExportPng {
    path: PathBuf,
    size: ImageSize,
    /// The variables as they were when the export was asked for.
    blackboard: Blackboard,
    write: fn(&Path, &[u8]) -> Result<()>,
}

impl ExportPng {
    pub fn new(
        path: PathBuf,
        size: ImageSize,
        blackboard: Blackboard,
        write: fn(&Path, &[u8]) -> Result<()>,
    ) -> Self {
        Self {
            path,
            size,
            blackboard,
            write,
        }
    }
}

impl std::fmt::Debug for ExportPng {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ExportPng")
            .field("path", &self.path)
            .field("size", &self.size)
            .finish()
    }
}

impl Task for ExportPng {
    type Output = CommandOutput;

    fn name(&self) -> String {
        format!("Export {}", utils::display_filename(&self.path))
    }

    /// The user or an agent asked for it.
    fn family(&self) -> Family {
        Family::Requested
    }

    /// The body only awaits its slices.
    fn lane(&self) -> Lane {
        Lane::Cpu
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// A job: it goes on when the client that asked for it hangs up.
    fn on_handle_drop(&self) -> HandleDrop {
        HandleDrop::Detach
    }

    fn visibility(&self) -> Visibility {
        Visibility::ProgressBar
    }

    /// Its render would compete with the live output.
    fn in_perform(&self) -> InPerform {
        InPerform::Refuse
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Ask {
            what_is_lost: format!("the image being exported to '{}'", self.path.display()),
        }
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, task: TaskContext) -> Result<CommandOutput> {
        let progress = task.progress();
        progress.set_total(4);
        progress.set_status("rendering");
        let (size, blackboard) = (self.size, self.blackboard);
        let readback = task
            .gpu(move |runtime: &mut Runtime| -> Result<_> {
                let image = runtime.render(&blackboard, size)?;
                runtime.submit_image_readback(&image)
            })
            .await??;
        progress.advance(1);
        progress.set_status("reading back");
        let pixels = readback.await?;
        progress.advance(1);
        progress.set_status("encoding");
        let png = task
            .cpu(move || encode_png(&pixels.into_rgba_image()?))
            .await??;
        progress.advance(1);
        progress.set_status("writing");
        let (path, write) = (self.path, self.write);
        task.blocking(move || write(&path, &png)).await??;
        progress.advance(1);
        progress.set_status("done");
        Ok(CommandOutput::Nothing)
    }
}
