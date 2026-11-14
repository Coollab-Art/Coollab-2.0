//! Whether the file the dialog would export to exists, asked off the UI
//! thread: the dialog shows Export or Replace once it knows.

use super::ImageExportDialog;
use crate::errors::{Errors, Location};
use crate::files;
use std::path::PathBuf;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskEnd, TaskHandle, TaskKey,
    Tasks, UserCancel, Visibility, WhenUnwanted,
};

/// How often an open dialog asks again whether its file exists, in seconds of
/// egui's clock: something else may create or delete it meanwhile.
const EXISTS_RECHECK_INTERVAL: f64 = 1.0;

/// The last answer about one path, and the check that will update it.
pub(super) struct ExistsCheck {
    path: PathBuf,
    /// `None` until the first check of this path answers.
    answer: Option<bool>,
    running: Option<TaskHandle<bool>>,
    /// egui's clock when the last check started.
    started_at: f64,
}

/// Whether a file exists, asked on the Blocking lane: a path on a network
/// share or a sleeping drive can take seconds to answer.
#[derive(Debug)]
struct FileExists {
    path: PathBuf,
}

impl Task for FileExists {
    type Output = bool;

    fn name(&self) -> String {
        format!(
            "Check whether {} exists",
            utils::display_filename(&self.path)
        )
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
    }

    /// The dialog shows the answer.
    fn family(&self) -> Family {
        Family::Visible
    }

    fn lane(&self) -> Lane {
        Lane::Blocking
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// The path changed or the dialog closed: the answer is not wanted.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Cancel
    }

    fn visibility(&self) -> Visibility {
        Visibility::Invisible
    }

    fn in_perform(&self) -> InPerform {
        InPerform::Continue
    }

    fn on_app_quit(&self) -> OnQuit {
        OnQuit::Cancel
    }

    fn user_cancel(&self) -> UserCancel {
        UserCancel::Allowed
    }

    fn key(&self) -> Option<(TaskKey, KeyPolicy)> {
        None
    }

    async fn run(self, _task: TaskContext) -> utils::Result<bool> {
        Ok(files::exists(&self.path))
    }
}

impl ImageExportDialog {
    /// Whether the file at the settings' path exists, as last checked; `None`
    /// while unknown, and while the dialog is closed.
    pub fn path_exists(&self) -> Option<bool> {
        self.exists
            .as_ref()
            .filter(|check| check.path == self.settings.path)
            .and_then(|check| check.answer)
    }

    /// Whether an existence check is in flight.
    pub fn is_checking(&self) -> bool {
        self.exists
            .as_ref()
            .is_some_and(|check| check.running.is_some())
    }

    /// Collects a finished check, and starts one for a new path or once the
    /// last answer is old.
    pub(super) fn update_exists_check(
        &mut self,
        ctx: &egui::Context,
        tasks: &Tasks,
        errors: &mut Errors,
    ) {
        let now = ctx.input(|input| input.time);
        let path = &self.settings.path;
        if path.as_os_str().is_empty() {
            self.exists = None;
            return;
        }
        if let Some(check) = &mut self.exists
            && let Some(end) = check.running.as_ref().and_then(TaskHandle::try_end)
        {
            check.running = None;
            match end {
                TaskEnd::Done(exists) => check.answer = Some(exists),
                TaskEnd::Cancelled => {}
                TaskEnd::Failed(error) => errors.report(
                    error
                        .context("could not check whether the export file exists")
                        .fix("choose the path again"),
                    Some(Location::ExportDialog),
                ),
            }
        }
        let due = match &self.exists {
            None => true,
            Some(check) if check.path != *path => true,
            Some(check) => {
                check.running.is_none() && now - check.started_at >= EXISTS_RECHECK_INTERVAL
            }
        };
        if due {
            match tasks.spawn(FileExists { path: path.clone() }) {
                Ok(running) => {
                    // The previous answer stands while the same path is
                    // checked again; a new path starts unknown.
                    let answer = self
                        .exists
                        .take()
                        .filter(|check| check.path == *path)
                        .and_then(|check| check.answer);
                    self.exists = Some(ExistsCheck {
                        path: path.clone(),
                        answer,
                        running: Some(running),
                        started_at: now,
                    });
                }
                // Refused only while shutting down.
                Err(error) => errors.report(
                    error.context("could not check whether the export file exists"),
                    Some(Location::ExportDialog),
                ),
            }
        }
        // A running check's end wakes a frame itself (the tasks' wake hook),
        // which then asks for the next recheck.
        if !self.is_checking() {
            ctx.request_repaint_after(Duration::from_secs_f64(EXISTS_RECHECK_INTERVAL));
        }
    }
}
