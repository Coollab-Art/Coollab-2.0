//! A Spray of orange particles - Init Color at its default - and Color over Life held at blue,
//! filtered by the condition `age > 0.5`: each particle turns blue once half a second old,
//! the young ones near the Spray's origin staying orange. The condition reads `age`, which the
//! system keeps for it. Frame 60 is a second in.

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
const COLOR_OVER_LIFE: RuleId = RuleId::from_raw(4);

pub fn test() -> Result<Project> {
    let particles = UiGraph {
        scene: PARTICLES,
        nodes: vec![
            ui_node(1, "spray", rule(SPRAY)),
            ui_node(2, "orange", rule(INIT_COLOR)),
            UiNode {
                filter: ParticleFilter {
                    sources: Vec::new(),
                    condition: Some("age > 0.5".to_owned()),
                },
                ..ui_node(3, "blue when old", rule(COLOR_OVER_LIFE))
            },
        ],
        connections: Vec::new(),
    };
    let blue = Value::Color(ColorValue::new(0.1, 0.3, 1.0, 1.0));
    let values = vec![
        (pin_key(NodeId::new(0, 1), "origin")?, vector(0.0, -0.8)),
        (pin_key(NodeId::new(0, 3), "start")?, blue.clone()),
        (pin_key(NodeId::new(0, 3), "end")?, blue),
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
        (COLOR_OVER_LIFE, "color_over_life"),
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
        .join("src/coollab_tests/particles/recoloured_when_old")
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
