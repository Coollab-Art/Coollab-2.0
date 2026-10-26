//! The project the editor has open: a new one, another one, this one saved
//! elsewhere. Each answers once the folder is read or written, by a task
//! (`project::SwitchProject`).

pub(in crate::command) mod new;
pub(in crate::command) mod open;
pub(in crate::command) mod open_dialog;
pub(in crate::command) mod save_as;
pub(in crate::command) mod save_as_dialog;

pub use new::New;
pub use open::Open;
pub use open_dialog::OpenDialog;
pub use save_as::SaveAs;
pub use save_as_dialog::SaveAsDialog;

use crate::command::{Availability, Command, CommandCompletion, CommandContext};
use crate::project::{Switch, SwitchProject};
use utils::Result;

fn switch_project(ctx: &CommandContext, switch: Switch) -> Result<CommandCompletion> {
    let handle = ctx.tasks.spawn(SwitchProject {
        switch,
        untitled_folder: ctx.projects.untitled_folder.clone(),
    })?;
    Ok(CommandCompletion::Pending(handle))
}

/// Saving as needs a project to save - there is none until the first one
/// has opened, at startup.
fn require_open_project(ctx: &CommandContext) -> Availability {
    match ctx.projects.current {
        Some(_) => Availability::Available,
        None => Availability::Unavailable {
            reason: "no project is open yet".to_owned(),
        },
    }
}

/// The file picker is modal to the editor's window: an editor without one -
/// a test's - has none to show.
fn require_window(ctx: &CommandContext) -> Availability {
    match ctx.dialog_parent {
        Some(_) => Availability::Available,
        None => Availability::Unavailable {
            reason: "there is no window to show the file picker in".to_owned(),
        },
    }
}

/// Opens the OS file picker, then runs the command made of the path picked.
#[cfg(not(target_arch = "wasm32"))]
fn pick_path(
    ctx: &CommandContext,
    dialog: rfd::AsyncFileDialog,
    pick: impl FnOnce(rfd::AsyncFileDialog) -> picker::Picking,
    then: fn(std::path::PathBuf) -> Box<dyn Command>,
    what: &'static str,
) -> Result<CommandCompletion> {
    let dialog = match ctx.dialog_parent {
        Some(window) => dialog.set_parent(window),
        None => dialog,
    };
    let handle = ctx.tasks.spawn(picker::PickPath {
        dialog: pick(dialog),
        then,
        what,
    })?;
    Ok(CommandCompletion::Pending(handle))
}

#[cfg(not(target_arch = "wasm32"))]
mod picker {
    use crate::command::{Command, CommandOutput};
    use crate::editor_state::EditorState;
    use std::path::PathBuf;
    use std::time::Duration;
    use tasks::{
        Family, InPerform, KeyPolicy, Lane, OnQuit, Task, TaskContext, TaskKey, UserCancel,
        Visibility, WhenUnwanted,
    };

    pub type Picking = std::pin::Pin<Box<dyn Future<Output = Option<rfd::FileHandle>> + Send>>;

    /// On the Main lane, for the reasons `image_export_dialog`'s picker
    /// gives: rfd creates the dialog at the first poll, which must be on the
    /// main thread.
    pub struct PickPath {
        pub dialog: Picking,
        pub then: fn(PathBuf) -> Box<dyn Command>,
        /// For the task's name: "where to save the project".
        pub what: &'static str,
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

        async fn run(self, task: TaskContext) -> utils::Result<CommandOutput> {
            let Some(file) = self.dialog.await else {
                return Ok(CommandOutput::Nothing);
            };
            let (path, then) = (file.path().to_owned(), self.then);
            // Through a command, so the change is seen like any other.
            task.main(move |editor: &mut EditorState| editor.push_boxed_command(then(path)))
                .await?;
            Ok(CommandOutput::Nothing)
        }
    }
}
