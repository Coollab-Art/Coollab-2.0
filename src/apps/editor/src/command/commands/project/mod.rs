//! The project the editor has open: a new one, another one, this one saved
//! elsewhere. Each answers once the folder is read or written, by a task
//! (`project::SwitchProject`).

pub(in crate::command) mod add_imported;
pub(in crate::command) mod clean_up;
pub(in crate::command) mod cleanup_dialog;
pub(in crate::command) mod import;
pub(in crate::command) mod import_dialog;
pub(in crate::command) mod import_folder_dialog;
pub(in crate::command) mod new;
pub(in crate::command) mod open;
pub(in crate::command) mod open_dialog;
pub(in crate::command) mod probe_sync;
pub(in crate::command) mod save_as;
pub(in crate::command) mod save_as_dialog;

pub use add_imported::AddImported;
pub use clean_up::CleanUp;
pub use cleanup_dialog::CleanupDialog;
pub use import::Import;
pub use import_dialog::ImportDialog;
pub use import_folder_dialog::ImportFolderDialog;
pub use new::New;
pub use open::Open;
pub use open_dialog::OpenDialog;
pub use probe_sync::ProbeSync;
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

/// Saving as, importing, cleaning up need a project - there is none until the
/// first one has opened, at startup.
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
pub(in crate::command) fn require_window(ctx: &CommandContext) -> Availability {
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
    pick: impl FnOnce(rfd::AsyncFileDialog) -> crate::file_picker::Picking,
    then: impl FnOnce(std::path::PathBuf) -> Box<dyn Command> + Send + 'static,
    what: &'static str,
) -> Result<CommandCompletion> {
    let handle =
        crate::file_picker::pick_path(ctx.tasks, ctx.dialog_parent, dialog, pick, then, what)?;
    Ok(CommandCompletion::Pending(handle))
}
