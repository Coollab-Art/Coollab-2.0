//! A particle scene placed in a graph scene: its particles the rows of the
//! word Table beside the test (`words.csv`, its `position` and `radius`
//! columns playing their roles), wired into its "Particles from Table", its
//! Gravity rule pulling them down at the strength the rule defaults to, and
//! the sprite renderer drawing them, its Table the system's without a wire.
//! The graph scene shows the particle scene's image. Frame 0 shows the words
//! where the Table puts them, frame 30 each half a second into its fall, all
//! at the same height below where it started: the same picture as the graph
//! test `particles/falling_words` without its drag, through the lowering of
//! the particle scene instead of a hand-built system.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::ir::UpdateRate;
use compiler::particles::Dimension;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, OutputDeclaration, ParticleRuleText, ParticleRules, ParticleScene,
    PopulationDeclaration, RuleCall, RuleId, SceneCall, UiNodeKind, built_in_scenes,
};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{CallableScene, CallableScenes, FileFormat, SceneHashes, SceneId};
use slots::{SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use utils::OptionExt;

const ROOT: SceneId = SceneId::from_raw(0);
const PARTICLES: SceneId = SceneId::from_raw(1);
const WORDS: SceneId = SceneId::from_raw(2);
const SPRITES: SceneId = SceneId::from_raw(3);
const GRAVITY: RuleId = RuleId::from_raw(4);

pub fn test() -> Result<Project> {
    let particles = UiGraph {
        scene: PARTICLES,
        nodes: vec![
            ui_node(1, "words", UiNodeKind::Scene(SceneCall::new(WORDS))),
            ui_node(
                2,
                "particles from table",
                UiNodeKind::Population(PopulationDeclaration {}),
            ),
            ui_node(3, "gravity", UiNodeKind::Rule(RuleCall { entry: GRAVITY })),
            ui_node(4, "sprites", UiNodeKind::Scene(SceneCall::new(SPRITES))),
        ],
        connections: vec![wire(0, "table", 1, GRAPH_UI_NODE_PIN)?],
    };
    let root = UiGraph {
        scene: ROOT,
        nodes: vec![
            ui_node(5, "particles", UiNodeKind::Scene(SceneCall::new(PARTICLES))),
            ui_node(
                6,
                "image",
                UiNodeKind::Output(OutputDeclaration {
                    id: SlotId::new("image")?,
                    label: "image".to_owned(),
                    slot_type: SlotType::RADIANCE_IMAGE,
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
/// the library, the sprite renderer built in, and the particle scene using
/// them.
fn scenes(particles: UiGraph) -> Result<CallableScenes> {
    let mut scenes = CallableScenes::new();
    let words = SceneCopySource::read(&beside_the_test("words.csv"))?;
    let sprites = built_in_scenes()
        .iter()
        .find(|scene| scene.id == "particles.sprites")
        .context("no built-in sprite renderer")?;
    let sprites = SceneCopySource::BuiltIn(sprites.source());
    for (id, name, source) in [(WORDS, "words", words), (SPRITES, "sprites", sprites)] {
        let hashes = SceneHashes::of_whole_source(source.version_hash());
        scenes.insert_keeping_compiles(CallableScene::from_source(id, name, hashes, source));
    }
    let gravity = ParticleRuleText::read(&beside_the_test("gravity.clbparticlerule"))?;
    let rules = ParticleRules::from([(GRAVITY, Ok(Arc::new(gravity.reflect()?)))]);
    let particles = ParticleScene::new(particles, Dimension::Two, scenes.clone(), rules);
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
