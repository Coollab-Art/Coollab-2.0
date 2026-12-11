use crate::command::commands::graph::require_place_at;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::placeable::PlaceAt;
use coollab_scenes::Format;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Pick files - images, videos, ISFs, ... - with the OS file picker, and import them: see `project.import`.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportDialog {
    #[serde(default)]
    pub filter: FileFilter,
    /// Where to place a node for each imported scene; none placed without it.
    #[serde(default)]
    pub place_at: Option<PlaceAt>,
}

/// The files the picker offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, JsonSchema)]
pub enum FileFilter {
    /// Every file: what it cannot import, it skips.
    #[default]
    Any,
    /// Only the files of a format.
    Format(Format),
}

impl Command for ImportDialog {
    #[cfg(not(target_arch = "wasm32"))]
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let dialog = match self.filter {
            FileFilter::Any => rfd::AsyncFileDialog::new(),
            FileFilter::Format(format) => {
                rfd::AsyncFileDialog::new().add_filter(format.plural_name(), &format.extensions())
            }
        };
        let place_at = self.place_at;
        let handle = crate::file_picker::pick_paths(
            ctx.tasks,
            ctx.dialog_parent,
            dialog,
            |dialog| Box::pin(dialog.pick_files()),
            move |paths| {
                Box::new(super::Import {
                    paths,
                    large_files: None,
                    place_at,
                })
            },
            "files to import",
        )?;
        Ok(CommandCompletion::Pending(handle))
    }

    #[cfg(target_arch = "wasm32")]
    fn execute(self: Box<Self>, _ctx: &mut CommandContext) -> Result<CommandCompletion> {
        Err(utils::unsupported_in_browser!("Importing files"))
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        let importable = match self.filter {
            FileFilter::Any => Availability::Available,
            FileFilter::Format(format) => Availability::from(&format.verify_importable()),
        };
        importable
            .and_then(|| super::require_window(ctx))
            .and_then(|| require_place_at(ctx, self.place_at))
    }

    fn display_name(&self) -> String {
        match self.filter {
            FileFilter::Any => "Import files...".to_owned(),
            FileFilter::Format(format) => format!("Import {}...", format.plural_name()),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

/// Only opens the picker: the import is `project.import`'s.
impl StaticRisk for ImportDialog {
    const RISK: Risk = Risk::NonDestructive;
}
