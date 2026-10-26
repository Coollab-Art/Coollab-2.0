use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick a project with the OS file picker, and open it.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenDialog;

impl Command for OpenDialog {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        super::pick_path(
            ctx,
            rfd::AsyncFileDialog::new().add_filter("Coollab project", &["coollab"]),
            |dialog| Box::pin(dialog.pick_file()),
            |path| Box::new(super::Open { path }),
            "a project to open",
        )
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Opening a project"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        super::require_window(ctx)
    }

    fn display_name(&self) -> String {
        "Open project...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for OpenDialog {
    const RISK: Risk = Risk::NonDestructive;
}
