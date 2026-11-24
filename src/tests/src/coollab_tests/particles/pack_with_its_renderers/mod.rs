//! A fountain particle scene - a Spray thrown from its Origin input, its particles made big by
//! Init Radius, under Gravity, drawn by soft Sprites (hardness 0) - placed twice as a pack in
//! another particle scene: from the left and from the right, each placement its own particles,
//! drawn apart, each filtered to its own source so that its Init Radius joins only its own births
//! (unfiltered, the two would set the radius of the same particles, a conflict). The first
//! placement brings its renderer, which draws every particle of the host; the second does not.
//! Frame 60 is a second in. `pack_without_its_renderers` is the same with neither bringing its
//! renderer.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::ir::UpdateRate;
use compiler::particles::{Dimension, ParticleFilter};
use coollab_formats::ui_graph::{INCLUDE_RENDERERS, UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BuiltInSource, GRAPH_UI_NODE_PIN, InputDeclaration, OutputDeclaration, ParticleRuleText,
    ParticleRules, ParticleScene, RuleCall, RuleId, SceneCall, UiNodeKind,
};
use coollab_scenes::SceneCopySource;
use glam::DVec2;
use runtime::{NodeId, ValueKey};
use scene_format::{CallableScene, CallableScenes, FileFormat, SceneHashes, SceneId};
use slots::prelude::{BoolValue, NormalizedValue, NumberValue, Value, Vector2Value};
use slots::{EditingSpec, SlotId, SlotPath, SlotType, TypeKind};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ROOT: SceneId = SceneId::from_raw(0);
const HOST: SceneId = SceneId::from_raw(1);
const FOUNTAIN: SceneId = SceneId::from_raw(2);
const SPRITES: SceneId = SceneId::from_raw(3);
const SPRAY: RuleId = RuleId::from_raw(4);
const GRAVITY: RuleId = RuleId::from_raw(5);
const INIT_RADIUS: RuleId = RuleId::from_raw(6);

pub fn test() -> Result<Project> {
    project(true)
}

/// The fountain placed twice in the host, the first placement bringing its renderer when
/// `first_brings_its_renderer`.
pub fn project(first_brings_its_renderer: bool) -> Result<Project> {
    let (left, right) = (NodeId::new(0, 1), NodeId::new(0, 2));
    let fountain = |counter, label, brings_its_renderer: bool| -> Result<UiNode> {
        Ok(UiNode {
            compile_time_values: [(
                SlotId::new(INCLUDE_RENDERERS)?,
                Value::Bool(BoolValue(brings_its_renderer)),
            )]
            .into(),
            // Its rules on its own particles: a pack is one source, all its own.
            filter: ParticleFilter {
                sources: vec![NodeId::new(0, counter)],
                condition: None,
            },
            ..ui_node(counter, label, UiNodeKind::Scene(SceneCall::new(FOUNTAIN)))
        })
    };
    let host = UiGraph {
        scene: HOST,
        nodes: vec![
            fountain(1, "left fountain", first_brings_its_renderer)?,
            fountain(2, "right fountain", false)?,
        ],
        connections: Vec::new(),
    };
    let mut values = vec![
        (pin_key(HOST, left, "origin")?, vector(-0.5, -0.8)),
        (pin_key(HOST, right, "origin")?, vector(0.5, -0.8)),
        (
            pin_key(FOUNTAIN, NodeId::new(0, 5), "radius")?,
            Value::Number(NumberValue(0.06)),
        ),
    ];
    // Read only while the fountain's renderer comes along.
    if first_brings_its_renderer {
        values.push((
            pin_key(FOUNTAIN, NodeId::new(0, 4), "hardness")?,
            Value::Normalized(NormalizedValue(0.0)),
        ));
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

/// The fountain: its Origin input wired into a Spray's, Init Radius, Gravity, and soft Sprites.
fn fountain_graph() -> Result<UiGraph> {
    let origin = InputDeclaration {
        id: SlotId::new("origin")?,
        label: "Origin".to_owned(),
        slot_type: SlotType::single(TypeKind::Vector2),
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
            ui_node(4, "soft", UiNodeKind::Scene(SceneCall::new(SPRITES))),
            ui_node(5, "big", UiNodeKind::Rule(RuleCall { entry: INIT_RADIUS })),
        ],
        connections: vec![UiConnection {
            from: UiNodeIndex(0),
            from_output: SlotPath::of_slot(SlotId::new(GRAPH_UI_NODE_PIN)?),
            to: UiNodeIndex(1),
            to_input: SlotPath::of_slot(SlotId::new("origin")?),
            conversion: None,
        }],
    })
}

/// A graph scene showing the host's image.
fn root() -> Result<UiGraph> {
    Ok(UiGraph {
        scene: ROOT,
        nodes: vec![
            ui_node(10, "host", UiNodeKind::Scene(SceneCall::new(HOST))),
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
/// the fountain and the host placing it.
fn scenes(host: UiGraph) -> Result<CallableScenes> {
    let mut rules = ParticleRules::new();
    for (id, file) in [
        (SPRAY, "spray"),
        (GRAVITY, "gravity"),
        (INIT_RADIUS, "init_radius"),
    ] {
        let text = ParticleRuleText::read(&beside_the_test(&format!("{file}.clbparticlerule")))?;
        rules.insert(id, Ok(Arc::new(text.reflect()?)));
    }
    let mut scenes = CallableScenes::new();
    let sprites = SceneCopySource::BuiltIn(BuiltInSource {
        id: "particles.sprites".to_owned(),
    });
    let hashes = SceneHashes::of_whole_source(sprites.version_hash());
    scenes.insert_keeping_compiles(CallableScene::from_source(
        SPRITES, "Sprites", hashes, sprites,
    ));
    let fountain = ParticleScene::new(
        fountain_graph()?,
        Dimension::Two,
        scenes.clone(),
        rules.clone(),
    );
    scenes.insert_keeping_compiles(CallableScene::from_source(
        FOUNTAIN,
        "fountain",
        SceneHashes::of_whole_source(1),
        fountain,
    ));
    // The host places no rule of its own.
    let host = ParticleScene::new(host, Dimension::Two, scenes.clone(), ParticleRules::new());
    scenes.insert_keeping_compiles(CallableScene::from_source(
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
    UiNode {
        instance_label: label.to_owned(),
        id: NodeId::new(0, counter),
        kind,
        update_rate: UpdateRate::EveryFrame,
        split_inputs: BTreeSet::new(),
        input_default: None,
        enabled: true,
        compile_time_values: Default::default(),
        filter: ParticleFilter::default(),
    }
}
