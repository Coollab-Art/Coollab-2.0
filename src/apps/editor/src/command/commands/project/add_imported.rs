use crate::command::commands::graph::{add_node, require_place_at};
use crate::command::commands::{Placing, SceneToRun, add_copy};
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{Dependencies, Edit, FileContent, PortableScene, SceneId};
use crate::placeable::PlaceAt;
use crate::project::{Imported, ImportedContent};
use coollab_scenes::{CopySource, SceneCopySource};
use egui_noodle::Selection;
use image_file::ImageSource;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::{OptionExt, Result};

/// Between the UiNodes of the scenes `place_at` places, side by side.
const SPACING: f32 = 250.0;

/// Add the scenes `project.import` made of the user's files, with the assets
/// they need, under their folders - one undo step - and, with `place_at`, a node
/// for each: the first as `place_at` says, the others beside it, unwired. A
/// file the project already stores is shared. Answers with the new scenes'
/// ids.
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
        if let Some(place_at) = self.place_at
            && let Some((first, others)) = added.split_first()
        {
            let placing = |scene: SceneId| Placing::Scene(SceneToRun::Scene(scene));
            let scene = (place_at.scene(ctx.document)).internal_context(
                "placing imported scenes where nothing is, which availability refuses",
            )?;
            let first = add_node(ctx, &placing(*first), place_at, None)?;
            // Where it went, which a wire it went into decides.
            let first_pos = (ctx.document.node(first).map(|node| node.pos))
                .internal_context("an imported scene's node is gone once placed")?;
            let mut nodes = vec![first];
            for (index, other) in others.iter().enumerate() {
                let top_left = first_pos + egui::vec2((index + 1) as f32 * SPACING, 0.0);
                let beside = PlaceAt::Free { scene, top_left };
                nodes.push(add_node(ctx, &placing(*other), beside, None)?);
            }
            ctx.node_graph.show_scene(scene);
            ctx.node_graph
                .set_selection(ctx.document, Selection::of_nodes(nodes));
        }
        Ok(CommandOutput::Json(serde_json::json!({ "scenes": added })).into())
    }

    fn availability(&self, ctx: &CommandContext) -> Availability {
        require_place_at(ctx, self.place_at)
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
        ImportedContent::Copied {
            path,
            source,
            default_functions,
            imports,
        } => {
            let version = FileContent::new(path, source, metadata, default_functions, imports)
                .version_in(ctx.library);
            let (id, edits) = ctx.document.add_edits(&name, version, ctx.library)?;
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
                dependencies: Dependencies::default(),
            };
            add_copy(ctx, scene)?
        }
    };
    if folder.is_some() {
        ctx.apply(Edit::SetFolder { scene: id, folder })?;
    }
    Ok(id)
}
