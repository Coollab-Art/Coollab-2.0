//! A fountain particle scene - a Spray thrown from its Origin input, its particles made big by Init
//! Size, under Gravity, drawn by soft Sprites (a Soft Shape of their Disk at a hardness of 0) -
//! placed twice as a pack in another particle scene: from the left and from the right, each
//! placement its own particles, drawn apart. A pack's rules and renderers reach its own particles
//! only: each Init Size joins its own births alone, so the two set no particle's size twice, and
//! each brings its renderer, drawing its own particles. Frame 60 is a second in.
//! `pack_without_its_renderers` is the same with neither bringing its renderer.

use super::SoftDisk;
use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::particles::Dimension;
use compiler::particles::ParticleShape;
use coollab_formats::ParticleSceneSettings;
use coollab_formats::shipped_modules;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex, include_renderers_id};
use coollab_formats::{
    BrickText, BuiltInSource, GRAPH_UI_NODE_PIN, InputDeclaration, OutputDeclaration,
    ParticleRules, ParticleScene, ParticleScenes, PlacedScene, RuleCall, RuleId, UiNodeKind,
};
use coollab_scenes::SceneCopySource;
use glam::DVec2;
use runtime::{NodeId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{BoolValue, NumberValue, Value, Vector2Value};
use slots::{EditingSpec, SlotId, SlotPath, SlotType, ValueType};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ROOT: SceneId = SceneId::from_raw(0);
const HOST: SceneId = SceneId::from_raw(1);
const FOUNTAIN: SceneId = SceneId::from_raw(2);
const SPRITES: SceneId = SceneId::from_raw(3);
const SPRAY: RuleId = RuleId::from_raw(4);
const GRAVITY: RuleId = RuleId::from_raw(5);
const INIT_SIZE: RuleId = RuleId::from_raw(6);

pub fn test() -> Result<Project> {
    project(true)
}

/// The fountain placed twice in the host, each placement bringing its renderer when
/// `bring_renderers`.
pub fn project(bring_renderers: bool) -> Result<Project> {
    let (left, right) = (NodeId::new(0, 1), NodeId::new(0, 2));
    let fountain = |counter, label| -> Result<UiNode> {
        Ok(UiNode {
            compile_time_values: [(
                include_renderers_id(),
                Value::Bool(BoolValue(bring_renderers)),
            )]
            .into(),
            ..ui_node(counter, label, UiNodeKind::pack(FOUNTAIN))
        })
    };
    let host = UiGraph {
        scene: HOST,
        nodes: vec![
            fountain(1, "left fountain")?,
            fountain(2, "right fountain")?,
        ],
        connections: Vec::new(),
    };
    let mut values = vec![
        (pin_key(HOST, left, "origin")?, vector(-0.5, -0.8)),
        (pin_key(HOST, right, "origin")?, vector(0.5, -0.8)),
        (
            pin_key(FOUNTAIN, NodeId::new(0, 5), "size")?,
            Value::Number(NumberValue(0.12)),
        ),
    ];
    // Read only while the fountain's renderer comes along.
    if bring_renderers {
        values.extend(soft_disk()?.values);
    }
    Ok(Project {
        graph: root()?,
        shown: UiNodeIndex(1),
        scenes: scenes(host)?,
        authored: Authored {
            values,
            tables: Default::default(),
        },
    })
}

/// What the fountain's Sprites draw its particles as: their Disk, at a hardness of 0.
fn soft_disk() -> Result<SoftDisk> {
    SoftDisk::new(FOUNTAIN, [6, 7], 0.0)
}

/// The fountain: its Origin input wired into a Spray's, Init Size, Gravity, and soft Sprites.
fn fountain_graph() -> Result<UiGraph> {
    let origin = InputDeclaration {
        id: SlotId::new("origin")?,
        label: "Origin".to_owned(),
        slot_type: SlotType::single(ValueType::Vector2),
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    };
    Ok(UiGraph {
        scene: FOUNTAIN,
        nodes: vec![
            UiNode {
                input_default: Some(vector(0.0, -0.8)),
                ..ui_node(1, "origin", UiNodeKind::Input(origin))
            },
            ui_node(2, "spray", UiNodeKind::Rule(RuleCall { entry: SPRAY })),
            ui_node(3, "gravity", UiNodeKind::Rule(RuleCall { entry: GRAVITY })),
            ui_node(4, "soft", UiNodeKind::Scene(PlacedScene::new(SPRITES))),
            ui_node(5, "big", UiNodeKind::Rule(RuleCall { entry: INIT_SIZE })),
        ]
        .into_iter()
        .chain(soft_disk()?.nodes)
        .collect(),
        connections: [UiConnection {
            from: UiNodeIndex(0),
            from_output: SlotPath::of_slot(SlotId::new(GRAPH_UI_NODE_PIN)?),
            to: UiNodeIndex(1),
            to_input: SlotPath::of_slot(SlotId::new("origin")?),
            conversion: None,
        }]
        .into_iter()
        .chain(SoftDisk::wires(5, 3)?)
        .collect(),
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

/// The rules beside the test, as a project copies them from the library, the built-in Sprites,
/// the shipped Disk and Soft Shape, the fountain and the host placing it.
fn scenes(host: UiGraph) -> Result<Scenes> {
    let mut rules = ParticleRules::new();
    for (id, file) in [
        (SPRAY, "spray"),
        (GRAVITY, "gravity"),
        (INIT_SIZE, "init_size"),
    ] {
        let text = BrickText::read(&beside_the_test(&format!("{file}.clbbrick")))?;
        rules.insert(
            id,
            Ok(Arc::new(text.reflect_rule(&shipped_modules())?).into()),
        );
    }
    let mut scenes = Scenes::new();
    SoftDisk::add_scenes(&mut scenes)?;
    let sprites = SceneCopySource::BuiltIn(BuiltInSource {
        id: "particles.sprites".to_owned(),
    });
    let hashes = SceneHashes::of_whole_source(sprites.version_hash());
    scenes.insert_keeping_compiles(Scene::from_source(
        SPRITES,
        "Sprites",
        hashes,
        sprites.with_modules(shipped_modules()),
    ));
    let fountain = Arc::new(ParticleScene::new(
        fountain_graph()?,
        ParticleSceneSettings {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
        },
        scenes.clone(),
        rules.clone(),
        ParticleScenes::new(),
    ));
    scenes.insert_keeping_compiles(Scene::from_shared_source(
        FOUNTAIN,
        "fountain",
        SceneHashes::of_whole_source(1),
        fountain.clone(),
    ));
    let packs = ParticleScenes::from([(FOUNTAIN, fountain)]);
    // The host places no rule of its own.
    let host = ParticleScene::new(
        host,
        ParticleSceneSettings {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
        },
        scenes.clone(),
        ParticleRules::new(),
        packs,
    );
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
        .join("src/coollab_tests/particles/pack_with_its_renderers")
        .join(file)
}

/// What the value set on the pin `input` of the UiNode `node` of `scene`, left unwired, is kept
/// under.
fn pin_key(scene: SceneId, node: NodeId, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::UnwiredNodeInput {
        scene,
        node,
        slot: SlotPath::of_slot(SlotId::new(input)?),
    })
}

fn vector(x: f64, y: f64) -> Value {
    Value::Vector2(Vector2Value(DVec2::new(x, y)))
}

fn ui_node(counter: u64, label: &str, kind: UiNodeKind) -> UiNode {
    UiNode::new(NodeId::new(0, counter), label, kind)
}
