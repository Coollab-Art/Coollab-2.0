use crate::command::commands::require_scene;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{
    AuthoredNode, Content, Edit, NewVersion, NodeId, PortableScene, SceneId, SceneNode,
    new_scene_id,
};
use crate::project::{Imported, ImportedContent, PlaceAt};
use scene_format::SceneFormat;
use schemars::JsonSchema;
use serde::Deserialize;
use std::collections::BTreeSet;
use utils::Result;

/// Between the nodes of the scenes `place_at` places, side by side.
const SPACING: f32 = 250.0;

/// Add the scenes `project.import` made of the user's files, with the assets
/// they need, under their tags - one undo step - and, with `place_at`, a node
/// for each. A file the project already stores is shared. Answers with the
/// new scenes' ids.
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
            ctx.node_graph
                .set_selection(nodes.into_iter().collect::<BTreeSet<NodeId>>());
        }
        Ok(CommandOutput::Json(serde_json::json!({ "scenes": added })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        match self.place_at {
            Some(place_at) => require_scene(ctx, place_at.scene),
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
    let Imported {
        name,
        tags,
        content,
    } = imported;
    let scene = match content {
        ImportedContent::Copied { path, source } => {
            let version = NewVersion::of_file(path, source);
            let (scene, edits) = ctx.document.scene_from(&name, version, None)?;
            for edit in edits {
                ctx.apply(edit)?;
            }
            scene
        }
        ImportedContent::Placed { asset: (id, asset) } => {
            ctx.apply(Edit::AddAsset { id, asset })?;
            // An image reads one file, whatever its format names it.
            let content = Content::Image(image_file::ImageFile {});
            let files = content
                .file_names()
                .into_iter()
                .map(|name| (name, id))
                .collect();
            PortableScene {
                name,
                origin: None,
                content,
                files,
            }
        }
    };
    let id = new_scene_id()?;
    ctx.apply(Edit::AddFileScene { id, scene })?;
    if !tags.is_empty() {
        ctx.apply(Edit::SetTags { scene: id, tags })?;
    }
    Ok(id)
}
