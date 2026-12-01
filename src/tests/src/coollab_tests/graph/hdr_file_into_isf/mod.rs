//! An HDR photo, `Radiance`, wired into an ISF reading `Color`s, an Image
//! Output giving what the ISF shows. The wire shows the `Radiance` as a
//! `Color` the way it does by default, tonemapped (ACES fitted): the bright
//! sky keeps its gradient instead of burning out to white, as the graph
//! test `conversion/tonemapped_hdr_image` shows with the conversion spelled
//! out.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, OutputDeclaration, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const PHOTO: SceneId = SceneId::from_raw(1);
const PASS_THROUGH: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let photo = ui_node("photo", UiNodeKind::Scene(PlacedScene::new(PHOTO)));
    let pass_through = ui_node(
        "pass through",
        UiNodeKind::Scene(PlacedScene::new(PASS_THROUGH)),
    );
    let image = ui_node("image", UiNodeKind::Output(image_output()?));
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![photo, pass_through, image],
        connections: vec![
            wire(0, "image", 1, "input_image")?,
            wire(1, "image", 2, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The photo and the ISF, as a project copies them from the library. The
/// photo is the model tests' own, which the graph test
/// `conversion/tonemapped_hdr_image` reads too: one copy of a 1.5 MB file.
fn scenes() -> Result<Scenes> {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut scenes = Scenes::new();
    for (id, name, path) in [
        (
            PHOTO,
            "photo",
            tests.join("model_tests/spruit_sunrise_1k_HDR.hdr"),
        ),
        (
            PASS_THROUGH,
            "pass through",
            tests.join("coollab_tests/graph/hdr_file_into_isf/pass_through.fs"),
        ),
    ] {
        let source = SceneCopySource::read(&path)?;
        scenes.insert_keeping_compiles(Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(source.version_hash()),
            source.with_modules(SharedModuleResolver::none()),
        ));
    }
    Ok(scenes)
}

fn image_output() -> Result<OutputDeclaration> {
    Ok(OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::RADIANCE_IMAGE,
        archetype_part: None,
    })
}

fn ui_node(label: &str, kind: UiNodeKind) -> UiNode {
    UiNode {
        input_default: None,
        instance_label: label.to_owned(),
        id: NodeId::new(0, utils::stable_hash(label)),
        kind,
        update_rate: UpdateRate::EveryFrame,
        split_inputs: BTreeSet::new(),
        enabled: true,
        compile_time_values: Default::default(),
        filter: Default::default(),
    }
}

/// From the output `output` of the UiNode at `from` into the input `input`
/// of the one at `to`, converting as the wire does by default.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    Ok(UiConnection {
        from: UiNodeIndex(from),
        from_output: SlotPath::parse(output)?,
        to: UiNodeIndex(to),
        to_input: SlotPath::parse(input)?,
        conversion: None,
    })
}
