use crate::command::commands::graph::place_node;
use crate::command::commands::{Placing, SceneToRun, add_copy, require_scene};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Edit, NewVersion, PortableScene, SceneId};
use crate::project::{Imported, ImportedContent, PlaceAt};
use coollab_scenes::{CopySource, SceneCopySource};
use egui_noodle::Selection;
use image_file::ImageSource;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Between the UiNodes of the scenes `place_at` places, side by side.
const SPACING: f32 = 250.0;

/// Add the scenes `project.import` made of the user's files, with the assets
/// they need, under their folders - one undo step - and, with `place_at`, a node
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
                let placing = Placing::Scene(SceneToRun::Scene(*scene));
                let place_at = PlaceAt {
                    at: place_at.at + egui::vec2(index as f32 * SPACING, 0.0),
                    wire: place_at.wire.filter(|_| index == 0),
                    ..place_at
                };
                nodes.push(place_node(ctx, &placing, place_at)?);
            }
            ctx.node_graph.show_scene(place_at.scene);
            ctx.node_graph.set_selection(Selection::of_nodes(nodes));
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
        folder,
        metadata,
        content,
    } = imported;
    let id = match content {
        ImportedContent::Copied { path, source } => {
            let version = NewVersion::of_file(path, source, metadata);
            let (id, edits) = ctx.document.add_edits(&name, version)?;
            for edit in edits {
                ctx.apply(edit)?;
            }
            id
        }
        ImportedContent::Placed { asset: (id, asset) } => {
            ctx.apply(Edit::AddAsset { id, asset })?;
            let scene = PortableScene {
                name,
                origin: None,
                metadata,
                source: CopySource::Scene(SceneCopySource::Image(ImageSource { image: id })),
            };
            add_copy(ctx, scene)?
        }
    };
    if folder.is_some() {
        ctx.apply(Edit::SetFolder { scene: id, folder })?;
    }
    Ok(id)
}
