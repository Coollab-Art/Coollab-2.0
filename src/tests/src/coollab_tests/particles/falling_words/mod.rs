//! A particle scene placed in a graph scene: its particles the rows of the
//! word Table beside the test (`words.csv`, its `position` and `size`
//! columns playing their roles), wired into its "Particles from Table", its
//! Gravity rule pulling them down at the strength the rule defaults to, and
//! no renderer placed: the sprite renderer draws them at its defaults, as
//! every particle scene with no renderer does. The graph scene shows the
//! particle scene's image. Frame 0 shows the words
//! where the Table puts them, frame 30 each half a second into its fall, all
//! at the same height below where it started: the same picture as the graph
//! test `particles/falling_words` without its drag, through the lowering of
//! the particle scene instead of a hand-built system.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use compiler::particles::Dimension;
use compiler::particles::ParticleShape;
use coollab_formats::ParticleSceneSettings;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, OutputDeclaration, ParticleRuleText, ParticleRules, ParticleScene,
    ParticleScenes, PlacedScene, RuleCall, RuleId, TableUse, UiNodeKind,
};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ROOT: SceneId = SceneId::from_raw(0);
const PARTICLES: SceneId = SceneId::from_raw(1);
const WORDS: SceneId = SceneId::from_raw(2);
const GRAVITY: RuleId = RuleId::from_raw(3);

pub fn test() -> Result<Project> {
    let particles = UiGraph {
        scene: PARTICLES,
        nodes: vec![
            ui_node(1, "words", UiNodeKind::Scene(PlacedScene::new(WORDS))),
            ui_node(2, "particles from table", TableUse::Population.kind()),
            ui_node(3, "gravity", UiNodeKind::Rule(RuleCall { entry: GRAVITY })),
        ],
        connections: vec![wire(0, "table", 1, GRAPH_UI_NODE_PIN)?],
    };
    let root = UiGraph {
        scene: ROOT,
        nodes: vec![
            ui_node(
                5,
                "particles",
                UiNodeKind::Scene(PlacedScene::new(PARTICLES)),
            ),
            ui_node(
                6,
                "image",
                UiNodeKind::Output(OutputDeclaration {
                    id: SlotId::new("image")?,
                    label: "image".to_owned(),
                    slot_type: SlotType::RADIANCE_IMAGE,
                    archetype_part: None,
                }),
            ),
        ],
        connections: vec![wire(0, "image", 1, GRAPH_UI_NODE_PIN)?],
    };
    Ok(Project {
        graph: root,
        shown: UiNodeIndex(1),
        scenes: scenes(particles)?,
        authored: Authored::default(),
    })
}

/// The Table and the rule beside the test, as a project copies them from
/// the library, and the particle scene using them.
fn scenes(particles: UiGraph) -> Result<Scenes> {
    let mut scenes = Scenes::new();
    let words = SceneCopySource::read(&beside_the_test("words.csv"))?;
    let hashes = SceneHashes::of_whole_source(words.version_hash());
    scenes.insert_keeping_compiles(Scene::from_source(
        WORDS,
        "words",
        hashes,
        words.with_modules(SharedModuleResolver::none()),
    ));
    let gravity = ParticleRuleText::read(&beside_the_test("gravity.clbparticlerule"))?;
    let rules = ParticleRules::from([(GRAVITY, Ok(Arc::new(gravity.reflect()?)))]);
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
        .join("src/coollab_tests/particles/falling_words")
        .join(file)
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
        filter: Default::default(),
    }
}

fn wire(from: usize, from_output: &str, to: usize, to_input: &str) -> Result<UiConnection> {
    Ok(UiConnection {
        from: UiNodeIndex(from),
        from_output: SlotPath::of_slot(SlotId::new(from_output)?),
        to: UiNodeIndex(to),
        to_input: SlotPath::of_slot(SlotId::new(to_input)?),
        conversion: None,
    })
}
