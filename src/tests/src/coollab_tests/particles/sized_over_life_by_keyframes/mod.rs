//! A Spray of particles living two seconds (Init Lifetime), born large (Init Size), shrunk over
//! their life by the shipped Size over Life, a Keyframes wired into its size - its keys a table
//! its UiNode holds, as the editor's document would: 1 until a quarter of their life, then 0.4, a
//! constant key each. The jump stays sharp: frame 60, a second in, shows the young particles near
//! the Spray's origin at their full size, and the older ones higher up all at 0.4 of it, none in
//! between.

use super::add_sprite_defaults;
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
use runtime::{AuthoredTables, NodeId, TableId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{NumberValue, Value};
use slots::{NamedTable, SlotId, SlotPath, SlotType, TableRows, ValueType};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use table::AuthoredTable;

const ROOT: SceneId = SceneId::from_raw(0);
const PARTICLES: SceneId = SceneId::from_raw(1);
const KEYFRAMES: SceneId = SceneId::from_raw(2);
const SPRAY: RuleId = RuleId::from_raw(3);
const LIFETIME: RuleId = RuleId::from_raw(4);
const SIZE_OVER_LIFE: RuleId = RuleId::from_raw(5);
const INIT_SIZE: RuleId = RuleId::from_raw(6);

pub fn test() -> Result<Project> {
    let keyframes = NodeId::new(0, 4);
    let born_large = ui_node(5, "born large", rule(INIT_SIZE));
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
            ui_node(3, "shrink", rule(SIZE_OVER_LIFE)),
            UiNode::new(
                keyframes,
                "keyframes",
                UiNodeKind::Scene(PlacedScene::new(KEYFRAMES)),
            ),
            born_large,
        ],
        connections: vec![UiConnection::new(
            UiNodeIndex(3),
            "main",
            UiNodeIndex(2),
            "size",
        )?],
    };
    let named = NamedTable::KeyframeTable(ValueType::Number);
    let keys = TableRows::read(
        &named,
        &serde_json::json!([
            {"position": 0, "value": 1, "interpolation": "Constant"},
            {"position": 0.25, "value": 0.4, "interpolation": "Constant"},
        ]),
    )?;
    let keys = AuthoredTable::of_declared(&named, &keys)?;
    let mut tables = AuthoredTables::new();
    tables.set(
        TableId::of_unwired_input(
            PARTICLES,
            keyframes,
            &SlotPath::of_slot(SlotId::new("keys")?),
        ),
        keys.cells()?,
    );
    Ok(Project {
        graph: root()?,
        shown: UiNodeIndex(1),
        scenes: scenes(particles)?,
        authored: Authored {
            values: vec![size],
            tables,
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

/// The rules - the Spray beside the test, the others shipped - as a project copies them from the
/// library, the shipped Keyframes, and the particle scene using them. Size over Life is a scene
/// too, as the project's entry holding it, where its function input's default is looked for.
fn scenes(particles: UiGraph) -> Result<Scenes> {
    let modules = shipped_modules();
    let mut rules = ParticleRules::new();
    let mut scenes = Scenes::new();
    let drawn_by_default = add_sprite_defaults(&mut scenes)?;
    for (id, path) in [
        (SPRAY, beside_the_test("spray.clbbrick")),
        (LIFETIME, shipped("Particles/Init Lifetime")),
        (SIZE_OVER_LIFE, shipped("Particles/Size over Life")),
        (INIT_SIZE, shipped("Particles/Init Size")),
    ] {
        let text = BrickText::read(&path)?;
        rules.insert(id, Ok(Arc::new(text.reflect_rule(&modules)?).into()));
        scenes.insert_keeping_compiles(brick_scene(id.entry(), "rule", text, &modules));
    }
    let keyframes = BrickText::read(&shipped("Bricks/Keyframes"))?;
    scenes.insert_keeping_compiles(brick_scene(KEYFRAMES, "Keyframes", keyframes, &modules));
    let particles = ParticleScene::new(
        particles,
        ParticleSceneSettings {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
        },
        scenes.clone(),
        rules,
        ParticleScenes::new(),
    )
    .drawing_by_default_with(drawn_by_default.clone());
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

fn beside_the_test(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/particles/sized_over_life_by_keyframes")
        .join(file)
}

fn rule(entry: RuleId) -> UiNodeKind {
    UiNodeKind::Rule(RuleCall { entry })
}

fn ui_node(counter: u64, label: &str, kind: UiNodeKind) -> UiNode {
    UiNode::new(NodeId::new(0, counter), label, kind)
}
