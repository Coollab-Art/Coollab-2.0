use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick folders with the OS file picker, and import the files in them of a format we read, filed under folders named after theirs: see `project.import`.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportFolderDialog;

impl Command for ImportFolderDialog {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let handle = crate::file_picker::pick_paths(
            ctx.tasks,
            ctx.dialog_parent,
            rfd::AsyncFileDialog::new(),
            |dialog| Box::pin(dialog.pick_folders()),
            |paths| {
                Box::new(super::Import {
                    paths,
                    large_files: None,
                    place_at: None,
                })
            },
            "folders to import",
        )?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Importing files"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_window(ctx)
    }

    fn display_name(&self) -> String {
        "Import a folder...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only opens the picker: the import is `project.import`'s.
impl StaticRisk for ImportFolderDialog {
    const RISK: Risk = Risk::NonDestructive;
}
