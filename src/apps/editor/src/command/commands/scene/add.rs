use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredSceneSpec, Edit, NodeIdMinter, SceneId, new_scene_id};
use compiler::particles::Dimension;
use coollab_formats::{AuthoredSceneKind, GraphTemplate, UiNodeKind};
use strum::IntoEnumIterator;
use egui::Pos2;
use schemars::JsonSchema;
use serde::Deserialize;
use utils::Result;

/// Add a scene after the others - a node graph made from a template, or a
/// particle scene - and show it. Answers with its id.
#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Add {
    pub scene: AddedScene,
}

/// What a scene is made from.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AddedScene {
    /// A node graph, holding the Inputs and Outputs playing `template`'s
    /// parts.
    Graph { template: GraphTemplate },
    Particles {
        #[schemars(with = "crate::command::schema::Dimension")]
        dimension: Dimension,
    },
}

impl AddedScene {
    /// What the user can add, as the palette and the scene bar list it: a
    /// graph of each template, then a particle scene.
    pub fn offered() -> Vec<AddedScene> {
        (GraphTemplate::iter().map(|template| AddedScene::Graph { template }))
            // TODO(Particles) a 3D particle scene, once a 3D renderer draws one.
            .chain([AddedScene::Particles {
                dimension: Dimension::Two,
            }])
            .collect()
    }

    /// What the user reads it as, in a list of them.
    pub fn label(self) -> &'static str {
        match self {
            AddedScene::Graph { template } => template.label(),
            AddedScene::Particles { .. } => AuthoredSceneKind::Particles.label(),
        }
    }
}

impl Command for Add {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let id = new_scene_id()?;
        let name = ctx
            .document
            .unused_scene_name(|number| format!("Scene {number}"));
        let spec = match self.scene {
            AddedScene::Graph { .. } => AuthoredSceneSpec::Graph,
            AddedScene::Particles { dimension } => AuthoredSceneSpec::Particles { dimension },
        };
        ctx.apply(Edit::AddScene { id, name, spec })?;
        if let AddedScene::Graph { template } = self.scene {
            for edit in template_ui_nodes(template, id, ctx.node_ids) {
                ctx.apply(edit)?;
            }
        }
        ctx.node_graph.show_scene(id);
        Ok(CommandOutput::Json(serde_json::json!({ "scene": id })).into())
    }

    fn availability(&self, _ctx: &CommandContext) -> Availability {
        Availability::Available
    }

    fn display_name(&self) -> String {
        match self.scene {
            AddedScene::Graph { template } => match template {
                GraphTemplate::ImageGenerator => "Add an image generator scene",
                GraphTemplate::ImageModifier => "Add an image modifier scene",
                GraphTemplate::ImageTransition => "Add an image transition scene",
                GraphTemplate::ImageBlend => "Add an image blend scene",
            }
            .to_owned(),
            AddedScene::Particles { .. } => "Add a particle scene".to_owned(),
        }
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Add {
    const RISK: Risk = Risk::Undoable;
}

/// The edits adding to the graph `scene` the UiNodes of `template`: its
/// inputs stacked on the left, its outputs on the right.
pub fn template_ui_nodes(
    template: GraphTemplate,
    scene: SceneId,
    node_ids: &mut NodeIdMinter,
) -> Vec<Edit> {
    const COLUMN_X: f32 = 300.0;
    const ROW_HEIGHT: f32 = 120.0;

    let (mut inputs, mut outputs) = (0.0, 0.0);
    (template.ui_nodes().into_iter())
        .map(|kind| {
            let (row, x) = match kind {
                UiNodeKind::Output(_) => (&mut outputs, COLUMN_X),
                _ => (&mut inputs, -COLUMN_X),
            };
            let pos = Pos2::new(x, *row * ROW_HEIGHT);
            *row += 1.0;
            Edit::AddNode {
                id: node_ids.mint(),
                scene,
                kind,
                pos,
            }
        })
        .collect()
}
