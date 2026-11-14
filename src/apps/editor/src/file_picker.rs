//! The OS file picker, and the command run with the path the user picks.
//! Native only: a browser has no path to pick.

use crate::command::{Command, CommandOutput};
use crate::editor_state::EditorState;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;
use tasks::{
    Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskHandle, TaskKey, Tasks,
    UserCancel, Visibility, WhenUnwanted,
};
use utils::Result;
use winit::window::Window;

pub type Picking = Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>>;

/// What picking several paths awaits.
pub type PickingSeveral = Pin<Box<dyn Future<Output = Option<Vec<rfd::FileHandle>>> + Send>>;

/// Opens `dialog`, modal to `window` when there is one, through `pick`
/// (`pick_file`, `save_file`, ...), then runs the command `then` makes of
/// the path picked. `what` names the task: "where to export the image".
pub fn pick_path(
    tasks: &Tasks,
    window: Option<&Window>,
    dialog: rfd::AsyncFileDialog,
    pick: impl FnOnce(rfd::AsyncFileDialog) -> Picking,
    then: impl FnOnce(PathBuf) -> Box<dyn Command> + Send + 'static,
    what: &'static str,
) -> Result<TaskHandle<CommandOutput>> {
    let dialog = match window {
        Some(window) => dialog.set_parent(window),
        None => dialog,
    };
    let picking = pick(dialog);
    tasks.spawn(PickPath {
        dialog: Box::pin(async move { picking.await.map(|file| vec![file]) }),
        then: Box::new(move |mut paths: Vec<PathBuf>| then(paths.remove(0))),
        what,
    })
}

/// [`pick_path`] for several paths at once (`pick_files`, `pick_folders`).
pub fn pick_paths(
    tasks: &Tasks,
    window: Option<&Window>,
    dialog: rfd::AsyncFileDialog,
    pick: impl FnOnce(rfd::AsyncFileDialog) -> PickingSeveral,
    then: impl FnOnce(Vec<PathBuf>) -> Box<dyn Command> + Send + 'static,
    what: &'static str,
) -> Result<TaskHandle<CommandOutput>> {
    let dialog = match window {
        Some(window) => dialog.set_parent(window),
        None => dialog,
    };
    tasks.spawn(PickPath {
        dialog: pick(dialog),
        then: Box::new(then),
        what,
    })
}

/// Awaits the picker. On the Main lane, because rfd wants the dialog
/// *created* on the main thread (its macOS fallback panics elsewhere) and it
/// creates it at the future's first poll; the picker itself then runs on a
/// thread of its own, modal to the editor window. Never on the UI thread: a
/// save picker's "replace this file?" prompt is a Win32 dialog box, which
/// Windows only shows once the thread's message queue is empty, and the
/// editor's never is - it stayed invisible and froze the editor
/// (`191-Command Buttons and Key Bindings.md`, `192-Task System.md`).
struct PickPath {
    /// Never empty when it answers.
    dialog: PickingSeveral,
    then: Box<dyn FnOnce(Vec<PathBuf>) -> Box<dyn Command> + Send>,
    what: &'static str,
}

impl std::fmt::Debug for PickPath {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PickPath")
            .field("what", &self.what)
            .finish()
    }
}

impl Task for PickPath {
    type Output = CommandOutput;

    fn name(&self) -> String {
        format!("Pick {}", self.what)
    }

    fn kind(&self) -> &'static str {
        utils::short_type_name::<Self>()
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

    /// A dialog holds the handle only to grey its button.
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

    async fn run(self, task: TaskContext) -> Result<CommandOutput> {
        let Some(files) = self.dialog.await.filter(|files| !files.is_empty()) else {
            return Ok(CommandOutput::Nothing);
        };
        let paths = files.iter().map(|file| file.path().to_owned()).collect();
        let then = self.then;
        // Through a command, so the change is seen like any other.
        task.main(move |editor: &mut EditorState| editor.push_boxed_command(then(paths)))
            .await?;
        Ok(CommandOutput::Nothing)
    }
}
