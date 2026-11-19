use super::{require_table, start_csv_export};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, Risk, StaticRisk,
};
use crate::document::SceneId;
use crate::preview_png::WriteMode;
use schemars::JsonSchema;
use serde::Deserialize;
use std::path::PathBuf;
use utils::Result;

/// Save a table as a CSV at `path`, replacing any file there - see
/// `table.export_csv`.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportCsvAndOverwrite {
    pub scene: SceneId,
    pub path: PathBuf,
}

impl Command for ExportCsvAndOverwrite {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        start_csv_export(ctx, self.scene, &self.path, WriteMode::Replace)
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_table(ctx, Some(self.scene))
    }

    fn display_name(&self) -> String {
        "Export a table as a CSV, replacing the file".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for ExportCsvAndOverwrite {
    const RISK: Risk = Risk::Destructive;
}
