pub(in crate::command) mod close;
pub(in crate::command) mod export;
pub(in crate::command) mod export_and_overwrite;
pub(in crate::command) mod open;
pub(in crate::command) mod set;

pub use close::Close;
pub use export::Export;
pub use export_and_overwrite::ExportAndOverwrite;
pub use open::Open;
pub use set::Set;

use crate::command::commands::preview::preview_availability;
use crate::command::{Availability, Command, CommandCompletion, CommandContext, CommandOutput};
use serde_json::json;
use utils::Result;

/// Available once the settings name a path - one the dialog does not know to
/// exist, unless `replace_command_id` is `None` - and the preview has been
/// rendered. What the dialog knows is checked off the UI thread; when it does
/// not know, the export itself refuses an existing file.
fn availability(ctx: &CommandContext, replace_command_id: Option<&str>) -> Availability {
    let path = &ctx.image_export_dialog.settings.path;
    if path.as_os_str().is_empty() {
        return Availability::Unavailable {
            reason: "no path to export to - choose one in File > Export image..., or set it with `image_export_dialog.set`".to_owned(),
        };
    }
    if let Some(replace_command_id) = replace_command_id
        && ctx.image_export_dialog.path_exists() == Some(true)
    {
        return Availability::Unavailable {
            reason: format!(
                "'{}' already exists - use `{replace_command_id}` to replace it, or choose another path",
                path.display()
            ),
        };
    }
    preview_availability(ctx)
}

/// Runs `export`, built from the settings, and closes the dialog once the
/// export has started: it runs as a job the user can follow from there, and
/// the dialog reports how it ends. Answers the export's task id at once;
/// `render.export_image` is the call that waits for the file.
fn run(ctx: &mut CommandContext, export: Box<dyn Command>) -> Result<CommandCompletion> {
    let path = ctx.image_export_dialog.settings.path.clone();
    let completion = ctx.execute_in_current_history_entry(export)?;
    Ok(match completion {
        CommandCompletion::Pending(handle) => {
            let task = handle.id().0;
            ctx.image_export_dialog.close();
            ctx.image_export_dialog.follow_export(handle, path);
            CommandOutput::Json(json!({ "task": task })).into()
        }
        CommandCompletion::Done(output) => {
            ctx.image_export_dialog.close();
            CommandCompletion::Done(output)
        }
        unavailable @ (CommandCompletion::Unavailable { .. }
        | CommandCompletion::NothingToDo { .. }) => unavailable,
    })
}
