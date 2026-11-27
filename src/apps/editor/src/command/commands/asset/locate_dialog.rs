use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::document::AssetId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick where a missing file went with the OS file picker: see `asset.relink`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocateDialog {
    pub asset: AssetId,
}

impl Command for LocateDialog {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let asset = self.asset;
        let handle = crate::file_picker::pick_path(
            ctx.tasks,
            ctx.dialog_parent,
            rfd::AsyncFileDialog::new(),
            |dialog| Box::pin(dialog.pick_file()),
            move |path| Box::new(super::Relink { asset, path }),
            "where a missing file went",
        )?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Relinking a file"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.document.asset(self.asset).is_none() {
            return Availability::unavailable(format!(
                "asset {} is no longer in the project",
                self.asset
            ));
        }
        crate::command::commands::project::require_window(ctx)
    }

    fn display_name(&self) -> String {
        "Locate...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only opens the picker.
impl StaticRisk for LocateDialog {
    const RISK: Risk = Risk::NonDestructive;
}
