use super::{require_table, scene_or_shown};
use crate::command::commands::project::require_window;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::document::SceneId;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick where to save a table as a CSV with the OS file picker, which asks
/// before replacing a file, and save it there - see `table.export_csv`.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportCsvDialog {
    /// The table the Table tab shows when left out.
    #[serde(default)]
    pub scene: Option<SceneId>,
}

impl Command for ExportCsvDialog {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = scene_or_shown(ctx, self.scene)?;
        let name = ctx
            .document
            .scene(scene)
            .map_or("Table", |scene| scene.name());
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter("CSV", &["csv"])
            .set_file_name(format!("{name}.csv"));
        let handle = crate::file_picker::pick_path(
            ctx.tasks,
            ctx.dialog_parent,
            dialog,
            |dialog| Box::pin(dialog.save_file()),
            move |path| Box::new(super::ExportCsvAndOverwrite { scene, path }),
            "where to export the table",
        )?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Exporting a table"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match require_window(ctx) {
            Availability::Available => require_table(ctx, self.scene),
            unavailable => unavailable,
        }
    }

    fn display_name(&self) -> String {
        "Export a table as a CSV...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only picks: the export is `table.export_csv_and_overwrite`'s, once the
/// picker asked.
impl StaticRisk for ExportCsvDialog {
    const RISK: Risk = Risk::NonDestructive;
}
