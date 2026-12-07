//! A Spray throwing from the left in a particle scene, beside a pack of a fountain throwing from
//! the right - its own Spray, an Init Color making its particles red, and Gravity - and the host's
//! own Gravity. A pack's rules reach its own sources' particles only, a host's every particle: the
//! right fountain is red and falls under both Gravities, the left one keeps the default white and
//! falls under the host's alone. Frame 60 is a second in.

use super::add_sprite_defaults;
use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::particles::Dimension;
use compiler::particles::ParticleShape;
use coollab_formats::ParticleSceneSettings;
use coollab_formats::shipped_modules;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BrickText, GRAPH_UI_NODE_PIN, OutputDeclaration, ParticleRules, ParticleScene, ParticleScenes,
    PlacedScene, RuleCall, RuleId, UiNodeKind,
};
use glam::DVec2;
use runtime::{NodeId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{ColorValue, Value, Vector2Value};
use slots::{SlotId, SlotPath, SlotType};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ROOT: SceneId = SceneId::from_raw(0);
const HOST: SceneId = SceneId::from_raw(1);
const FOUNTAIN: SceneId = SceneId::from_raw(2);
const SPRAY: RuleId = RuleId::from_raw(3);
const INIT_COLOR: RuleId = RuleId::from_raw(4);
const GRAVITY: RuleId = RuleId::from_raw(5);

pub fn test() -> Result<Project> {
    let host = UiGraph {
        scene: HOST,
        nodes: vec![
            ui_node(1, "left spray", rule(SPRAY)),
            ui_node(2, "gravity", rule(GRAVITY)),
            ui_node(3, "red fountain", UiNodeKind::pack(FOUNTAIN)),
        ],
        connections: Vec::new(),
    };
    let fountain = UiGraph {
        scene: FOUNTAIN,
        nodes: vec![
            ui_node(4, "right spray", rule(SPRAY)),
            ui_node(5, "red", rule(INIT_COLOR)),
            ui_node(6, "gravity", rule(GRAVITY)),
        ],
        connections: Vec::new(),
    };
    let values = vec![
        (pin_key(HOST, 1, "origin")?, vector(-0.6, -0.8)),
        (pin_key(FOUNTAIN, 4, "origin")?, vector(0.6, -0.8)),
        (
            pin_key(FOUNTAIN, 5, "color")?,
            Value::Color(ColorValue::new(1.0, 0.1, 0.1, 1.0)),
        ),
    ];
    Ok(Project {
        graph: root()?,
        shown: UiNodeIndex(1),
        scenes: scenes(host, fountain)?,
        authored: Authored {
            values,
            tables: Default::default(),
        },
    })
}

/// A graph scene showing the host's image.
fn root() -> Result<UiGraph> {
    Ok(UiGraph {
        scene: ROOT,
        nodes: vec![
            ui_node(10, "host", UiNodeKind::Scene(PlacedScene::new(HOST))),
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
        connections: vec![UiConnection {
            from: UiNodeIndex(0),
            from_output: SlotPath::of_slot(SlotId::new("image")?),
            to: UiNodeIndex(1),
            to_input: SlotPath::of_slot(SlotId::new(GRAPH_UI_NODE_PIN)?),
            conversion: None,
        }],
    })
}

/// The rules beside the test, as a project copies them from the library, the fountain and the
/// host placing it.
fn scenes(host: UiGraph, fountain: UiGraph) -> Result<Scenes> {
    let mut rules = ParticleRules::new();
    for (id, file) in [
        (SPRAY, "spray"),
        (INIT_COLOR, "init_color"),
        (GRAVITY, "gravity"),
    ] {
        let text = BrickText::read(&beside_the_test(&format!("{file}.clbbrick")))?;
        rules.insert(
            id,
            Ok(Arc::new(text.reflect_rule(&shipped_modules())?).into()),
        );
    }
    let mut scenes = Scenes::new();
    let drawn_by_default = add_sprite_defaults(&mut scenes)?;
    let fountain = Arc::new(
        ParticleScene::new(
            fountain,
            ParticleSceneSettings {
                dimension: Dimension::Two,
                shape: ParticleShape::Disk,
            },
            scenes.clone(),
            rules.clone(),
            ParticleScenes::new(),
        )
        .drawing_by_default_with(drawn_by_default.clone()),
    );
    scenes.insert_keeping_compiles(Scene::from_shared_source(
        FOUNTAIN,
        "fountain",
        SceneHashes::of_whole_source(1),
        fountain.clone(),
    ));
    let packs = ParticleScenes::from([(FOUNTAIN, fountain)]);
    let host = ParticleScene::new(
        host,
        ParticleSceneSettings {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
        },
        scenes.clone(),
        rules,
        packs,
    )
    .drawing_by_default_with(drawn_by_default.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        HOST,
        "host",
        SceneHashes::of_whole_source(2),
        host,
    ));
    Ok(scenes)
}

fn beside_the_test(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/particles/pack_colours_its_own")
        .join(file)
}

/// What the value set on the pin `input` of the UiNode `counter` of the particle scene `scene`,
/// left unwired, is kept under.
fn pin_key(scene: SceneId, counter: u64, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::UnwiredNodeInput {
        scene,
        node: NodeId::new(0, counter),
        slot: SlotPath::of_slot(SlotId::new(input)?),
    })
}

fn vector(x: f64, y: f64) -> Value {
    Value::Vector2(Vector2Value(DVec2::new(x, y)))
}

fn rule(entry: RuleId) -> UiNodeKind {
    UiNodeKind::Rule(RuleCall { entry })
}

fn ui_node(counter: u64, label: &str, kind: UiNodeKind) -> UiNode {
    UiNode::new(NodeId::new(0, counter), label, kind)
}
