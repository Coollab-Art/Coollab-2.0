use crate::command::commands::project::{self, require_open_project, require_window};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick an audio file with the OS file picker, and make it what the project hears: see
/// `project.import`.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PickFile;

impl Command for PickFile {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let dialog =
            rfd::AsyncFileDialog::new().add_filter("Audio files", control::AUDIO_FILE_EXTENSIONS);
        let handle = crate::file_picker::pick_path(
            ctx.tasks,
            ctx.dialog_parent,
            dialog,
            |dialog| Box::pin(dialog.pick_file()),
            |path| {
                Box::new(project::Import {
                    paths: vec![path],
                    large_files: None,
                    place_at: None,
                })
            },
            "the audio file to hear",
        )?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Picking an audio file"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_open_project(ctx).and_then(|| require_window(ctx))
    }

    fn display_name(&self) -> String {
        "Hear an audio file...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only opens the picker: the import is `project.import`'s.
impl StaticRisk for PickFile {
    const RISK: Risk = Risk::NonDestructive;
}
