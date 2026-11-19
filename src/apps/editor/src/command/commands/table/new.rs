use crate::command::commands::{add_file_scene, require_scene};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Asset, AssetFile, AssetId, AuthoredNode, Edit, PortableScene, SceneNode};
use crate::project::PlaceAt;
use coollab_scenes::FileSource;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{SlotId, TypeKind};
use table::{ColumnDeclaration, TableSource};
use utils::Result;

/// What a new table starts with: two number columns, headed by their ids,
/// and a few rows.
const NEW_TABLE_CSV: &str = "x,y\n0,0\n0.5,0.25\n1,1\n";

/// Make a table in the project - two number columns, `x` and `y`, of a few
/// rows, all editable in the Table tab - and, with `place_at`, a node for
/// it, selected. Answers with the table's scene id.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct New {
    #[serde(default)]
    pub place_at: Option<PlaceAt>,
}

impl Command for New {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let rows = AssetId::new()?;
        ctx.apply(Edit::AddAsset {
            id: rows,
            asset: Asset {
                file: AssetFile::Authored {
                    extension: "csv".to_owned(),
                    text: NEW_TABLE_CSV.to_owned(),
                },
                copy_from: None,
                content_hash: None,
                revision: 0,
                refreshed_by: ctx.document.own_name(),
            },
        })?;
        let column = |id: &str| -> Result<ColumnDeclaration> {
            Ok(ColumnDeclaration {
                id: SlotId::new(id)?,
                kind: TypeKind::Number,
                role: None,
                label: None,
            })
        };
        let scene = add_file_scene(
            ctx,
            PortableScene {
                name: "Table".to_owned(),
                origin: None,
                source: FileSource::Table(TableSource {
                    columns: vec![column("x")?, column("y")?],
                    rows,
                }),
            },
        )?;
        let mut node = None;
        if let Some(place_at) = self.place_at {
            let id = ctx.node_ids.mint();
            ctx.apply(Edit::AddNode {
                id,
                scene: place_at.scene,
                authored: AuthoredNode::Scene(SceneNode { scene }),
                pos: place_at.at,
            })?;
            ctx.node_graph.show_scene(place_at.scene);
            ctx.node_graph.select_only(id);
            node = Some(id);
        }
        Ok(CommandOutput::Json(serde_json::json!({ "scene": scene, "node": node })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match self.place_at {
            Some(place_at) => require_scene(ctx, place_at.scene),
            None => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        "New table".to_owned()
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for New {
    const RISK: Risk = Risk::Undoable;
}
