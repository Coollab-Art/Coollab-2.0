//! Two Sprays in one particle scene, one throwing from the left and one from the right, and two
//! Init Color rules, each filtered to one Spray's particles: the left fountain is red, the right
//! one cyan, each Init joining only its Spray's births. Unfiltered, the two Init Color rules
//! would set the colour of the same particles, a conflict. Frame 60 is a second of both
//! fountains under Gravity.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::ir::UpdateRate;
use compiler::particles::ParticleShape;
use compiler::particles::{Dimension, ParticleFilter};
use coollab_formats::ParticleSceneSettings;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, OutputDeclaration, ParticleRuleText, ParticleRules, ParticleScene,
    ParticleScenes, RuleCall, RuleId, SceneCall, UiNodeKind,
};
use glam::DVec2;
use runtime::{NodeId, ValueKey};
use scene_format::{CallableScene, CallableScenes, FileFormat, SceneHashes, SceneId};
use slots::prelude::{ColorValue, Value, Vector2Value};
use slots::{SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ROOT: SceneId = SceneId::from_raw(0);
const PARTICLES: SceneId = SceneId::from_raw(1);
const SPRAY: RuleId = RuleId::from_raw(2);
const INIT_COLOR: RuleId = RuleId::from_raw(3);
const GRAVITY: RuleId = RuleId::from_raw(4);

pub fn test() -> Result<Project> {
    let (left, right) = (NodeId::new(0, 1), NodeId::new(0, 2));
    let colour_of = |counter, label, source| UiNode {
        filter: ParticleFilter {
            sources: vec![source],
            condition: None,
        },
        ..ui_node(counter, label, rule(INIT_COLOR))
    };
    let particles = UiGraph {
        scene: PARTICLES,
        nodes: vec![
            ui_node(1, "left spray", rule(SPRAY)),
            ui_node(2, "right spray", rule(SPRAY)),
            colour_of(3, "red", left),
            colour_of(4, "cyan", right),
            ui_node(5, "gravity", rule(GRAVITY)),
        ],
        connections: Vec::new(),
    };
    let values = vec![
        (pin_key(left, "origin")?, vector(-0.6, -0.8)),
        (pin_key(right, "origin")?, vector(0.6, -0.8)),
        (
            pin_key(NodeId::new(0, 3), "color")?,
            Value::Color(ColorValue::new(1.0, 0.1, 0.1, 1.0)),
        ),
        (
            pin_key(NodeId::new(0, 4), "color")?,
            Value::Color(ColorValue::new(0.1, 0.9, 1.0, 1.0)),
        ),
    ];
    Ok(Project {
        graph: root()?,
        shown: UiNodeIndex(1),
        scenes: scenes(particles)?,
        authored: Authored {
            values,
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
                UiNodeKind::Scene(SceneCall::new(PARTICLES)),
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
        connections: vec![UiConnection {
            from: UiNodeIndex(0),
            from_output: SlotPath::of_slot(SlotId::new("image")?),
            to: UiNodeIndex(1),
            to_input: SlotPath::of_slot(SlotId::new(GRAPH_UI_NODE_PIN)?),
            conversion: None,
        }],
    })
}

/// The rules beside the test, as a project copies them from the library, and the particle scene
/// using them.
fn scenes(particles: UiGraph) -> Result<CallableScenes> {
    let mut rules = ParticleRules::new();
    for (id, file) in [
        (SPRAY, "spray"),
        (INIT_COLOR, "init_color"),
        (GRAVITY, "gravity"),
    ] {
        let text = ParticleRuleText::read(&beside_the_test(&format!("{file}.clbparticlerule")))?;
        rules.insert(id, Ok(Arc::new(text.reflect()?)));
    }
    let mut scenes = CallableScenes::new();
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
    scenes.insert_keeping_compiles(CallableScene::from_source(
        PARTICLES,
        "particles",
        SceneHashes::of_whole_source(0),
        particles,
    ));
    Ok(scenes)
}

fn beside_the_test(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/particles/coloured_by_source")
        .join(file)
}

/// What the value set on the pin `input` of the UiNode `node` of the particle scene, left
/// unwired, is kept under.
fn pin_key(node: NodeId, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::UnwiredNodeInput {
        scene: PARTICLES,
        node,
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
