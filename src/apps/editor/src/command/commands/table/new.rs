use super::new_id;
use crate::command::commands::require_scene;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, SceneCall, UiNodeKind, new_scene_id};
use crate::project::PlaceAt;
use runtime::ColumnId;
use scene_format::EntryMetadata;
use schemars::JsonSchema;
use serde::Deserialize;
use slots::TypeKind;
use table::{AuthoredTable, Column, Row, RowId};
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
        let columns = ["x", "y"]
            .into_iter()
            .zip(0..)
            .map(|(name, creation_rank)| {
                Ok(Column {
                    id: ColumnId::from_raw(new_id()?),
                    name: name.to_owned(),
                    kind: TypeKind::Number,
                    alpha: None,
                    role: None,
                    creation_rank,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let rows = NEW_TABLE_ROWS
            .iter()
            .map(|texts| {
                Ok(Row {
                    id: RowId::from_raw(new_id()?),
                    cells: columns
                        .iter()
                        .zip(texts)
                        .map(|(column, text)| (column.id, (*text).to_owned()))
                        .collect(),
                })
            })
            .collect::<Result<_>>()?;
        let scene = new_scene_id()?;
        ctx.apply(Edit::AddTable {
            id: scene,
            name: "Table".to_owned(),
            origin: None,
            metadata: EntryMetadata::default(),
            table: AuthoredTable { columns, rows },
        })?;
        let mut node = None;
        if let Some(place_at) = self.place_at {
            let id = ctx.node_ids.mint();
            ctx.apply(Edit::AddNode {
                id,
                scene: place_at.scene,
                kind: UiNodeKind::Scene(SceneCall::new(scene)),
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
