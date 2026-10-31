use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AssetId, AuthoredNode, Edit, NodeId, SceneId, SceneNode};
use crate::project::{Imported, PlaceAt};
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeMap;
use utils::Result;

/// Between the nodes of the scenes `place_at` places, side by side.
const SPACING: f32 = 250.0;

/// Add the scenes `project.import` made of the user's files, with the assets
/// they need, under their tags - one undo step - and, with `place_at`, a node
/// for each. An ISF's image the project already stores is shared. Answers
/// with the new scenes' ids.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddImported {
    pub scenes: Vec<Imported>,
    #[serde(default)]
    pub place_at: Option<PlaceAt>,
}

impl Command for AddImported {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let mut added = Vec::new();
        for imported in self.scenes {
            added.push(add(ctx, imported)?);
        }
        if let Some(place_at) = self.place_at {
            let mut nodes = Vec::new();
            for (index, scene) in added.iter().enumerate() {
                let id = ctx.node_ids.mint();
                ctx.apply(Edit::AddNode {
                    id,
                    scene: place_at.scene,
                    authored: AuthoredNode::Scene(SceneNode { scene: *scene }),
                    pos: place_at.at + egui::vec2(index as f32 * SPACING, 0.0),
                })?;
                nodes.push(id);
            }
            ctx.node_graph.show_scene(place_at.scene);
            ctx.node_graph.set_selection(
                nodes
                    .into_iter()
                    .collect::<std::collections::BTreeSet<NodeId>>(),
            );
        }
        Ok(CommandOutput::Json(serde_json::json!({ "scenes": added })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match self.place_at {
            Some(place_at) => super::super::require_scene(ctx, place_at.scene),
            None => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        match self.scenes.len() {
            1 => "Import a file".to_owned(),
            count => format!("Import {count} files"),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for AddImported {
    const RISK: Risk = Risk::Undoable;
}

/// Adds one imported scene with its assets, and answers its id.
fn add(ctx: &mut CommandContext, imported: Imported) -> Result<SceneId> {
    let id = SceneId::new()?;
    let tags = match imported {
        Imported::Image {
            scene,
            asset: (asset_id, asset),
            tags,
        } => {
            ctx.apply(Edit::AddAsset {
                id: asset_id,
                asset,
            })?;
            ctx.apply(Edit::AddImage { id, scene })?;
            tags
        }
        Imported::Isf {
            mut scene,
            assets,
            tags,
        } => {
            // An image the project stores already is shared.
            let mut renamed = BTreeMap::<AssetId, AssetId>::new();
            for (asset_id, asset) in assets {
                let shared = asset
                    .content_hash
                    .and_then(|content_hash| ctx.document.asset_holding(content_hash));
                match shared {
                    Some(shared) => {
                        renamed.insert(asset_id, shared);
                    }
                    None => ctx.apply(Edit::AddAsset {
                        id: asset_id,
                        asset,
                    })?,
                }
            }
            for asset in scene.imported.values_mut() {
                *asset = renamed.get(asset).copied().unwrap_or(*asset);
            }
            let definition = scene.parse(ctx.document.assets())?;
            ctx.apply(Edit::AddIsf {
                id,
                copy: scene,
                definition,
            })?;
            tags
        }
    };
    if !tags.is_empty() {
        ctx.apply(Edit::SetTags { scene: id, tags })?;
    }
    Ok(id)
}
