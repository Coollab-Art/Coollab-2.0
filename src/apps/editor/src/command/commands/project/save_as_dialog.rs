use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick a new folder for the project with the OS file picker, and save it
/// there - see `project.save_as`.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveAsDialog;

impl Command for SaveAsDialog {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        super::pick_path(
            ctx,
            rfd::AsyncFileDialog::new().set_file_name("My project"),
            |dialog| Box::pin(dialog.save_file()),
            |path| Box::new(super::SaveAs { path }),
            "where to save the project",
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Saving a project"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match super::require_window(ctx) {
            Availability::Available => super::require_open_project(ctx),
            unavailable => unavailable,
        }
    }

    fn display_name(&self) -> String {
        "Save project as...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for SaveAsDialog {
    const RISK: Risk = Risk::NonDestructive;
}
