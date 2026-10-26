use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::document::SCENE_FILE_EXTENSION;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick a `.coollab-scene` file with the OS file picker, and add its scene to
/// the project - see `scene.import`.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportDialog;

impl Command for ImportDialog {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let handle = crate::file_picker::pick_path(
            ctx.tasks,
            ctx.dialog_parent,
            rfd::AsyncFileDialog::new().add_filter("Coollab scene", &[SCENE_FILE_EXTENSION]),
            |dialog| Box::pin(dialog.pick_file()),
            |path| Box::new(super::Import { path }),
            "a scene to import",
        )?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Importing a scene"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        crate::command::commands::project::require_window(ctx)
    }

    fn display_name(&self) -> String {
        "Import scene...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ImportDialog {
    const RISK: Risk = Risk::NonDestructive;
}
