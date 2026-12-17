use crate::command::commands::switcher::AddLayer;
use crate::command::commands::switcher::add_layer::verify_defaults_loaded;
use crate::command::{
    Availability, Coalesce, Command, CommandCompletion, CommandContext, CommandOutput, Risk,
    StaticRisk,
};
use crate::document::{AuthoredSceneSpec, Edit, graph_scene_edits, new_scene_id};
use compiler::particles::Dimension;
use compiler::particles::ParticleShape;
use coollab_formats::{AuthoredSceneKind, GraphTemplate, ParticleSceneSettings};
use scene_format::EntryMetadata;
use schemars::JsonSchema;
use serde::Deserialize;
use strum::IntoEnumIterator;
use utils::Result;

/// Add a scene after the others - a node graph made from a template, a
/// particle scene, or a Switcher of four columns and one layer - and show it.
/// Answers with its id.
#[derive(Clone, Hash, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Add {
    pub scene: NewScene,
}

/// What a new scene is made from.
#[derive(Clone, Copy, Debug, Hash, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NewScene {
    /// A node graph, holding the Inputs and Outputs playing `template`'s
    /// parts.
    Graph {
        template: GraphTemplate,
    },
    Particles {
        #[schemars(with = "crate::command::schema::Dimension")]
        dimension: Dimension,
    },
    Switcher,
}

impl NewScene {
    /// What the user can add: a graph of each template, a particle scene, then a Switcher.
    pub fn offered() -> Vec<NewScene> {
        (GraphTemplate::iter().map(|template| NewScene::Graph { template }))
            // TODO(Particles) a 3D particle scene, once a 3D renderer draws one.
            .chain([
                NewScene::Particles {
                    dimension: Dimension::Two,
                },
                NewScene::Switcher,
            ])
            .collect()
    }

    /// What the user reads it as, in a list of them.
    pub fn label(self) -> &'static str {
        match self {
            NewScene::Graph { template } => template.label(),
            NewScene::Particles { .. } => AuthoredSceneKind::Particles.label(),
            NewScene::Switcher => "Switcher",
        }
    }
}

impl Command for Add {
    fn execute(self: Box<Self>, ctx: &mut CommandContext) -> Result<CommandCompletion> {
        let id = new_scene_id()?;
        let name = ctx
            .document
            .unused_scene_name(|number| format!("Scene {number}"));
        let edits = match self.scene {
            NewScene::Graph { template } => graph_scene_edits(id, name, template, ctx.node_ids),
            NewScene::Particles { dimension } => vec![Edit::AddScene {
                id,
                name,
                spec: AuthoredSceneSpec::Particles(ParticleSceneSettings {
                    dimension,
                    shape: ParticleShape::default(),
                }),
                metadata: EntryMetadata::default(),
            }],
            NewScene::Switcher => {
                let scene = Edit::AddScene {
                    id,
                    name,
                    spec: AuthoredSceneSpec::Switcher,
                    metadata: EntryMetadata::default(),
                };
                // An arbitrary width, which the user changes.
                let columns = (0..4).map(|order| Edit::AddGridColumn {
                    scene: id,
                    id: ctx.node_ids.mint(),
                    name: None,
                    order: f64::from(order),
                });
                std::iter::once(scene).chain(columns).collect()
            }
        };
        for edit in edits {
            ctx.apply(edit)?;
        }
        if matches!(self.scene, NewScene::Switcher) {
            Box::new(AddLayer {
                scene: id,
                name: None,
            })
            .execute(ctx)?;
        }
        ctx.node_graph.show_scene(id);
        Ok(CommandOutput::Json(serde_json::json!({ "scene": id })).into())
    }

    /// A Switcher waits for the library to hold what its first layer nests.
    fn availability(&self, ctx: &CommandContext) -> Availability {
        match self.scene {
            NewScene::Switcher => Availability::from(&verify_defaults_loaded(ctx)),
            NewScene::Graph { .. } | NewScene::Particles { .. } => Availability::Available,
        }
    }

    fn display_name(&self) -> String {
        format!("Add a scene: {}", self.scene.label())
    }

    fn coalesce(&self) -> Option<Coalesce> {
        None
    }
}

impl StaticRisk for Add {
    const RISK: Risk = Risk::Undoable;
}
