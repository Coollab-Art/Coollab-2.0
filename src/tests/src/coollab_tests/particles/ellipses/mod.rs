//! A particle scene of disks, its particles the rows of the Table beside the test (`sizes.csv`,
//! its `position` and `size` columns playing their roles), each of a size whose sides differ but
//! one, and no renderer placed: the default sprites draw each as the ellipse its size bounds -
//! wide, tall, a round one, a thin one, one a few pixels across - their edges crisp all around,
//! where an ellipse's distance scaled by one side would blur its narrow ends. `rectangles` is the
//! same Table in a scene of boxes.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::ir::UpdateRate;
use compiler::particles::Dimension;
use compiler::particles::ParticleShape;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, OutputDeclaration, ParticleRules, ParticleScene, ParticleScenes, SceneCall,
    TableUse, UiNodeKind,
};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{CallableScene, CallableScenes, FileFormat, SceneHashes, SceneId};
use slots::{SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const PARTICLES: SceneId = SceneId::from_raw(1);
const SIZES: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    project(ParticleShape::Disk)
}

/// The Table's particles in a particle scene of `shape`, placed in a graph scene showing its
/// image.
pub fn project(shape: ParticleShape) -> Result<Project> {
    let particles = UiGraph {
        scene: PARTICLES,
        nodes: vec![
            ui_node(1, "sizes", UiNodeKind::Scene(SceneCall::new(SIZES))),
            ui_node(2, "particles from table", TableUse::Population.kind()),
        ],
        connections: vec![wire(0, "table", 1, GRAPH_UI_NODE_PIN)?],
    };
    let root = UiGraph {
        scene: ROOT,
        nodes: vec![
            ui_node(3, "particles", UiNodeKind::Scene(SceneCall::new(PARTICLES))),
            ui_node(
                4,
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
        scenes: scenes(particles, shape)?,
        authored: Authored::default(),
    })
}

/// The Table beside the test, as a project copies it from the library, and the particle scene of
/// `shape` using it.
fn scenes(particles: UiGraph, shape: ParticleShape) -> Result<CallableScenes> {
    let mut scenes = CallableScenes::new();
    let sizes = SceneCopySource::read(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/coollab_tests/particles/ellipses/sizes.csv"),
    )?;
    let hashes = SceneHashes::of_whole_source(sizes.version_hash());
    scenes.insert_keeping_compiles(CallableScene::from_source(SIZES, "sizes", hashes, sizes));
    let particles = ParticleScene::new(
        particles,
        Dimension::Two,
        shape,
        scenes.clone(),
        ParticleRules::new(),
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
