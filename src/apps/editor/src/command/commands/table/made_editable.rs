use super::table_of;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Asset, AssetFile, AssetId, Edit, SceneId};
use coollab_scenes::FileSource;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{Result, internal_error};

/// Hold a table's rows in the project as `text`, the CSV `table.make_editable`
/// read off the UI thread, so its cells can be edited. Its file stays as it
/// was, for the other scenes using it. One undo step.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MadeEditable {
    pub scene: SceneId,
    pub text: String,
}

impl Command for MadeEditable {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let (table, _) =
            table_of(ctx.document, self.scene).map_err(|reason| internal_error!("{reason}"))?;
        let mut table = table.clone();
        let origin = ctx
            .document
            .scene(self.scene)
            .and_then(|scene| scene.origin())
            .cloned();
        let rows = AssetId::new()?;
        ctx.apply(Edit::AddAsset {
            id: rows,
            asset: Asset {
                file: AssetFile::Authored {
                    extension: "csv".to_owned(),
                    text: self.text,
                },
                copy_from: None,
                content_hash: None,
                revision: 0,
                refreshed_by: ctx.document.own_name(),
            },
        })?;
        table.rows = rows;
        ctx.apply(Edit::UpdateFileScene {
            id: self.scene,
            origin,
            source: FileSource::Table(table),
        })?;
        Ok(CommandOutput::Nothing.into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match table_of(ctx.document, self.scene) {
            Ok((_, asset)) if matches!(asset.file, AssetFile::Authored { .. }) => {
                Availability::Unavailable {
                    reason: format!("the rows of table {} are editable already", self.scene),
                }
            }
            Ok(_) => Availability::Available,
            Err(reason) => Availability::Unavailable { reason },
        }
    }

    fn display_name(&self) -> String {
        "Make a table editable".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for MadeEditable {
    const RISK: Risk = Risk::Undoable;
}
