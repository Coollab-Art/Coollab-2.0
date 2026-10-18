//! The Browse button, and the OS save-file picker it opens. Native only: a
//! browser has no path to pick.

use super::set_path;
use crate::editor_state::EditorState;
use crate::errors::{Errors, Location};
use crate::widgets::{self, Enabled};
use egui::{Button, Ui};
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskHandle, TaskKey, Tasks,
    UserCancel, Visibility, WhenUnwanted,
};
use winit::window::Window;

/// Awaits the OS save-file picker and sets the dialog's path to what the
/// user picked. On the Main lane, because rfd wants the dialog *created* on
/// the main thread (its macOS fallback panics elsewhere) and it creates it
/// at the future's first poll; the picker itself then runs on a thread of
/// its own, modal to the editor window. Never on the UI thread: its "replace
/// this file?" prompt is a Win32 dialog box, which Windows only shows once
/// the thread's message queue is empty, and the editor's never is - it
/// stayed invisible and froze the editor
/// (`191-Command Buttons and Key Bindings.md`, `192-Task System.md`).
struct PickExportPath {
    dialog: std::pin::Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>>,
}

impl std::fmt::Debug for PickExportPath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PickExportPath")
    }
}

impl Task for PickExportPath {
    type Output = ();

    fn name(&self) -> String {
        "Pick where to export the image".to_owned()
    }

    /// The user is looking at the picker.
    fn family(&self) -> Family {
        Family::Awaited
    }

    fn lane(&self) -> Lane {
        Lane::Main
    }

    fn deadline(&self) -> Option<Duration> {
        None
    }

    /// The dialog holds the handle only to grey its button.
    fn when_unwanted(&self) -> WhenUnwanted {
        WhenUnwanted::Continue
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

    async fn run(self, task: TaskContext) -> utils::Result<()> {
        let Some(file) = self.dialog.await else {
            return Ok(());
        };
        let path = file.path().to_owned();
        // Through a command, so the change is seen like any other.
        task.main(move |editor: &mut EditorState| editor.push_command(set_path(path)))
            .await
    }
}

pub(super) fn show_browse_button(
    ui: &mut Ui,
    window: Option<&Window>,
    picking_file: &mut Option<TaskHandle<()>>,
    tasks: &Tasks,
    errors: &mut Errors,
) {
    let enabled = Enabled::when(picking_file.is_none(), "The file picker is already open.");
    let clicked = widgets::add_enabled(ui, enabled, Button::new("Browse...")).clicked();
    if clicked {
        let mut dialog = rfd::AsyncFileDialog::new()
            .add_filter("PNG", &["png"])
            .set_file_name("image.png");
        if let Some(window) = window {
            dialog = dialog.set_parent(window);
        }
        match tasks.spawn(PickExportPath {
            dialog: Box::pin(dialog.save_file()),
        }) {
            Ok(handle) => *picking_file = Some(handle),
            // Refused only while shutting down.
            Err(error) => errors.report(
                error
                    .context("the file picker could not open")
                    .fix("type the path instead"),
                Some(Location::ExportDialog),
            ),
        }
    }
}
