use crate::command::commands::{add_file_scene, require_scene};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Asset, AssetId, AuthoredNode, Edit, PortableScene, SceneNode};
use crate::project::PlaceAt;
use coollab_scenes::FileSource;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::{SlotId, TypeKind};
use table::{ColumnDeclaration, CsvCells, TableSource};
use utils::Result;

/// The rows a new table starts with, a cell per column, `x` then `y`.
const NEW_TABLE_ROWS: [[&str; 2]; 3] = [["0", "0"], ["0.5", "0.25"], ["1", "1"]];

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
        let columns = vec![
            ColumnDeclaration::new(SlotId::new("x")?, TypeKind::Number),
            ColumnDeclaration::new(SlotId::new("y")?, TypeKind::Number),
        ];
        let mut cells = CsvCells::empty(&columns);
        for (row, texts) in NEW_TABLE_ROWS.iter().enumerate() {
            cells.insert_row(row, &columns)?;
            for (column, text) in columns.iter().zip(texts) {
                cells.set_cell(row, &column.id, (*text).to_owned())?;
            }
        }
        let rows = AssetId::new()?;
        ctx.apply(Edit::AddAsset {
            id: rows,
            asset: Asset::authored("csv", cells.to_csv()?, ctx.document.own_name()),
        })?;
        let scene = add_file_scene(
            ctx,
            PortableScene {
                name: "Table".to_owned(),
                origin: None,
                source: FileSource::Table(TableSource { columns, rows }),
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
