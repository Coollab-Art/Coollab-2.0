//! A Spray throwing a wide fan and two Sprites renderers with complementary filters: the particles
//! left of the middle drawn soft (hardness 0), those right of it crisp (hardness 1), both into the
//! scene's one image. Each renderer draws only the particles passing its filter, compacted into a
//! Table of their own: no particle is drawn twice, none is missed. Frame 60 is a second in.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use compiler::particles::ParticleShape;
use compiler::particles::{Dimension, ParticleFilter};
use coollab_formats::ParticleSceneSettings;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    BuiltInSource, GRAPH_UI_NODE_PIN, OutputDeclaration, ParticleRuleText, ParticleRules,
    ParticleScene, ParticleScenes, PlacedScene, RuleCall, RuleId, UiNodeKind,
};
use coollab_scenes::SceneCopySource;
use glam::DVec2;
use runtime::{NodeId, ValueKey};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::prelude::{NormalizedValue, NumberValue, Value, Vector2Value};
use slots::{SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ROOT: SceneId = SceneId::from_raw(0);
const PARTICLES: SceneId = SceneId::from_raw(1);
const SPRITES: SceneId = SceneId::from_raw(2);
const SPRAY: RuleId = RuleId::from_raw(3);

pub fn test() -> Result<Project> {
    let sprites = |counter, label, condition: &str| UiNode {
        filter: ParticleFilter {
            sources: Vec::new(),
            condition: Some(condition.to_owned()),
        },
        ..ui_node(counter, label, UiNodeKind::Scene(PlacedScene::new(SPRITES)))
    };
    let particles = UiGraph {
        scene: PARTICLES,
        nodes: vec![
            ui_node(1, "spray", UiNodeKind::Rule(RuleCall { entry: SPRAY })),
            sprites(2, "soft on the left", "position.x < 0.0"),
            sprites(3, "crisp on the right", "position.x >= 0.0"),
        ],
        connections: Vec::new(),
    };
    let values = vec![
        (
            pin_key(1, "origin")?,
            Value::Vector2(Vector2Value(DVec2::new(0.0, -0.8))),
        ),
        (pin_key(1, "spread")?, Value::Number(NumberValue(1.0))),
        (
            pin_key(2, "hardness")?,
            Value::Normalized(NormalizedValue(0.0)),
        ),
        (
            pin_key(3, "hardness")?,
            Value::Normalized(NormalizedValue(1.0)),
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
        connections: vec![UiConnection {
            from: UiNodeIndex(0),
            from_output: SlotPath::of_slot(SlotId::new("image")?),
            to: UiNodeIndex(1),
            to_input: SlotPath::of_slot(SlotId::new(GRAPH_UI_NODE_PIN)?),
            conversion: None,
        }],
    })
}

/// The Spray beside the test, as a project copies it from the library, the built-in Sprites, and
/// the particle scene using them.
fn scenes(particles: UiGraph) -> Result<Scenes> {
    let spray = ParticleRuleText::read(&beside_the_test("spray.clbparticlerule"))?;
    let rules = ParticleRules::from([(SPRAY, Ok(Arc::new(spray.reflect()?)))]);
    let mut scenes = Scenes::new();
    let sprites = SceneCopySource::BuiltIn(BuiltInSource {
        id: "particles.sprites".to_owned(),
    });
    let hashes = SceneHashes::of_whole_source(sprites.version_hash());
    scenes.insert_keeping_compiles(Scene::from_source(
        SPRITES,
        "Sprites",
        hashes,
        sprites.with_modules(SharedModuleResolver::none()),
    ));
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

fn beside_the_test(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/particles/two_filtered_renderers")
        .join(file)
}

/// What the value set on the pin `input` of the UiNode `counter` of the particle scene, left
/// unwired, is kept under.
fn pin_key(counter: u64, input: &str) -> Result<ValueKey> {
    Ok(ValueKey::UnwiredNodeInput {
        scene: PARTICLES,
        node: NodeId::new(0, counter),
        slot: SlotPath::of_slot(SlotId::new(input)?),
    })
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
