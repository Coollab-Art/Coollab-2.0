use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::document::SCENE_FILE_EXTENSION;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Pick where to export the scene shown in the Nodes tab with the OS file
/// picker, and export it there - see `scene.export`.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportDialog;

impl Command for ExportDialog {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let scene = ctx
            .node_graph
            .shown_scene(ctx.document)
            .internal_context("exporting with no scene, which availability refuses")?;
        let name = ctx
            .document
            .scene(scene)
            .map_or_else(|| "Scene".to_owned(), |shown| shown.name().to_owned());
        let handle = crate::file_picker::pick_path(
            ctx.tasks,
            ctx.dialog_parent,
            rfd::AsyncFileDialog::new()
                .add_filter("Coollab scene", &[SCENE_FILE_EXTENSION])
                .set_file_name(format!("{name}.{SCENE_FILE_EXTENSION}")),
            |dialog| Box::pin(dialog.save_file()),
            move |path| Box::new(super::Export { scene, path }),
            "where to export the scene",
        )?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Exporting a scene"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        if ctx.node_graph.shown_scene(ctx.document).is_none() {
            return Availability::Unavailable {
                reason: "the project has no scene yet".to_owned(),
            };
        }
        crate::command::commands::project::require_window(ctx)
    }

    fn display_name(&self) -> String {
        "Export scene...".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Replaces the file picked, which the picker asks about.
impl StaticRisk for ExportDialog {
    const RISK: Risk = Risk::Destructive;
}
