//! The shipped Spray of particles living two seconds (Init Lifetime), born large (Init Size), and
//! the shipped Opacity over Life wired the fixture beside the test, an opacity falling straight
//! from 1 to 0 over a life, read as the function of the age. The particles' colour stays opaque
//! white: what fades is their opacity, an `Opacity`, which their sprite draws white at that alpha,
//! never grey. Frame 60, a second in, shows the young particles near the Spray's origin nearly
//! opaque white, fading out higher up, those a second old half transparent.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::particles::{Dimension, ParticleShape};
use coollab_formats::shipped_modules;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BrickText, GRAPH_UI_NODE_PIN, OutputDeclaration, ParticleRules, ParticleScene,
    ParticleSceneSettings, ParticleScenes, PlacedScene, RuleCall, RuleId, UiNodeKind,
};
use runtime::{NodeId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{NumberValue, Value};
use slots::{SlotId, SlotPath, SlotType};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ROOT: SceneId = SceneId::from_raw(0);
const PARTICLES: SceneId = SceneId::from_raw(1);
const LINEAR_FADE: SceneId = SceneId::from_raw(2);
const SPRAY: RuleId = RuleId::from_raw(3);
const LIFETIME: RuleId = RuleId::from_raw(4);
const OPACITY_OVER_LIFE: RuleId = RuleId::from_raw(5);
const INIT_SIZE: RuleId = RuleId::from_raw(6);

pub fn test() -> Result<Project> {
    let born_large = ui_node(4, "born large", rule(INIT_SIZE));
    let size = (
        ValueKey::UnwiredNodeInput {
            scene: PARTICLES,
            node: born_large.id,
            slot: SlotPath::of_slot(SlotId::new("size")?),
        },
        Value::Number(NumberValue(0.12)),
    );
    let particles = UiGraph {
        scene: PARTICLES,
        nodes: vec![
            ui_node(1, "spray", rule(SPRAY)),
            ui_node(2, "lifetime", rule(LIFETIME)),
            ui_node(3, "fade", rule(OPACITY_OVER_LIFE)),
            born_large,
            ui_node(
                5,
                "linear fade",
                UiNodeKind::Scene(PlacedScene::new(LINEAR_FADE)),
            ),
        ],
        connections: vec![UiConnection::new(
            UiNodeIndex(4),
            "main",
            UiNodeIndex(2),
            "opacity",
        )?],
    };
    Ok(Project {
        graph: root()?,
        shown: UiNodeIndex(1),
        scenes: scenes(particles)?,
        authored: Authored {
            values: vec![size],
            tables: Default::default(),
        },
    })
}

/// A graph scene showing the particle scene's image.
fn root() -> Result<UiGraph> {
    Ok(UiGraph {
        scene: ROOT,
        nodes: vec![
            ui_node(
                10,
                "particles",
                UiNodeKind::Scene(PlacedScene::new(PARTICLES)),
            ),
            ui_node(
                11,
                "image",
                UiNodeKind::Output(OutputDeclaration {
                    id: SlotId::new("image")?,
                    label: "image".to_owned(),
                    slot_type: SlotType::RADIANCE_IMAGE,
                    archetype_part: None,
                }),
            ),
        ],
        connections: vec![UiConnection::new(
            UiNodeIndex(0),
            "image",
            UiNodeIndex(1),
            GRAPH_UI_NODE_PIN,
        )?],
    })
}

/// The shipped rules, as a project copies them from the library, each a scene too, as the
/// project's entry holding it, the fixture beside the test, and the particle scene using them.
fn scenes(particles: UiGraph) -> Result<Scenes> {
    let modules = shipped_modules();
    let mut rules = ParticleRules::new();
    let mut scenes = Scenes::new();
    for (id, name) in [
        (SPRAY, "Spray"),
        (LIFETIME, "Init Lifetime"),
        (OPACITY_OVER_LIFE, "Opacity over Life"),
        (INIT_SIZE, "Init Size"),
    ] {
        let text = BrickText::read(&shipped(&format!("Particles/{name}")))?;
        rules.insert(id, Ok(Arc::new(text.reflect_rule(&modules)?).into()));
        scenes.insert_keeping_compiles(brick_scene(id.entry(), name, text, &modules));
    }
    let fade = BrickText::read(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/coollab_tests/particles/faded_by_opacity_over_life/linear_fade.clbbrick"),
    )?;
    scenes.insert_keeping_compiles(brick_scene(LINEAR_FADE, "linear fade", fade, &modules));
    let particles = ParticleScene::new(
        particles,
        ParticleSceneSettings {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
        },
        scenes.clone(),
        rules,
        ParticleScenes::new(),
    );
    scenes.insert_keeping_compiles(Scene::from_source(
        PARTICLES,
        "particles",
        SceneHashes::of_whole_source(0),
        particles,
    ));
    Ok(scenes)
}

fn brick_scene(
    id: SceneId,
    name: &str,
    text: BrickText,
    modules: &compiler::SharedModuleResolver,
) -> Scene {
    Scene::from_source(
        id,
        name,
        SceneHashes::of_whole_source(utils::stable_hash(text.text())),
        text.with_modules(modules.clone()),
    )
}

/// The shipped library's file at `path`, without its extension.
fn shipped(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../apps/editor/res/Library")
        .join(format!("{path}.clbbrick"))
}

fn rule(entry: RuleId) -> UiNodeKind {
    UiNodeKind::Rule(RuleCall { entry })
}

fn ui_node(counter: u64, label: &str, kind: UiNodeKind) -> UiNode {
    UiNode::new(NodeId::new(0, counter), label, kind)
}
