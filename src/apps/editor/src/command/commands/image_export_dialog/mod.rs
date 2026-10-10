pub(in crate::command) mod close;
pub(in crate::command) mod export;
pub(in crate::command) mod open;
pub(in crate::command) mod replace;
pub(in crate::command) mod set;

pub use close::Close;
pub use export::Export;
pub use open::Open;
pub use replace::Replace;
pub use set::Set;

use crate::command::commands::preview::{preview_availability, refuse_existing_file};
use crate::command::{Availability, Command, CommandCompletion, CommandContext};
use utils::Result;

/// Available once the settings name a path - one that does not exist yet
/// unless `replace_command_id` is `None` - and the preview has been rendered.
fn availability(ctx: &CommandContext, replace_command_id: Option<&str>) -> Availability {
    let path = &ctx.image_export_dialog.settings.path;
    if path.as_os_str().is_empty() {
        return Availability::Unavailable {
            reason: "no path to export to - choose one in File > Export image..., or set it with `image_export_dialog.set`".to_owned(),
        };
    }
    if let Some(replace_command_id) = replace_command_id
        && let refused @ Availability::Unavailable { .. } =
            refuse_existing_file(path, replace_command_id)
    {
        return refused;
    }
    preview_availability(ctx)
}

/// Runs `export`, built from the settings, and closes the dialog once the
/// export has started: it runs as a job the user can follow from there.
fn run(ctx: &mut CommandContext, export: Box<dyn Command>) -> Result<CommandCompletion> {
    let completion = ctx.execute_in_current_history_entry(export)?;
    if let CommandCompletion::Done(_) | CommandCompletion::Pending(_) = completion {
        ctx.image_export_dialog.close();
    }
    Ok(completion)
}
