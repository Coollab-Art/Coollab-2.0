//! A PNG, a `Color` in 8 bits, wired into an ISF blurring it, an Image
//! Output giving what the ISF shows: the test pattern, softened, as bright
//! as the file. A no-regression guard for the 8-bit case: the ISF renders in
//! what it reads, 8 bits here, and nothing is tonemapped - a `Color` never
//! is, and the output declares one.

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
const PATTERN: SceneId = SceneId::from_raw(1);
const BLUR: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let pattern = ui_node("pattern", UiNodeKind::Scene(PlacedScene::new(PATTERN)));
    let blur = ui_node("blur", UiNodeKind::Scene(PlacedScene::new(BLUR)));
    let image = ui_node("image", UiNodeKind::Output(image_output()?));
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![pattern, blur, image],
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

/// The test pattern and the ISF, as a project copies them from the library.
fn scenes() -> Result<Scenes> {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut scenes = Scenes::new();
    for (id, name, path) in [
        (
            PATTERN,
            "pattern",
            tests.join("test-images/test_pattern_small.png"),
        ),
        (
            BLUR,
            "blur",
            tests.join("src/coollab_tests/graph/png_through_isf_blur/blur.fs"),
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
/// of the one at `to`.
fn wire(from: usize, output: &str, to: usize, input: &str) -> Result<UiConnection> {
    Ok(UiConnection {
        from: UiNodeIndex(from),
        from_output: SlotPath::parse(output)?,
        to: UiNodeIndex(to),
        to_input: SlotPath::parse(input)?,
        conversion: None,
    })
}
