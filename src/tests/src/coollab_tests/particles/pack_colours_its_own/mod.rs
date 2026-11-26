//! A Spray throwing from the left in a particle scene, beside a pack of a fountain throwing from
//! the right - its own Spray, an Init Color making its particles red, and Gravity - and the host's
//! own Gravity. A pack's rules reach its own sources' particles only, a host's every particle: the
//! right fountain is red and falls under both Gravities, the left one keeps the default white and
//! falls under the host's alone. Frame 60 is a second in.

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
            ui_node(
                3,
                "red fountain",
                UiNodeKind::Scene(SceneCall::pack(FOUNTAIN)),
            ),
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

/// The rules beside the test, as a project copies them from the library, the fountain and the
/// host placing it.
fn scenes(host: UiGraph, fountain: UiGraph) -> Result<CallableScenes> {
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
    let fountain = Arc::new(ParticleScene::new(
        fountain,
        ParticleSceneSettings {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
        },
        scenes.clone(),
        rules.clone(),
        ParticleScenes::new(),
    ));
    scenes.insert_keeping_compiles(CallableScene::from_shared_source(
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
    );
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
