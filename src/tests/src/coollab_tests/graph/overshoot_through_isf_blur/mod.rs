//! An ISF rendering into a FLOAT pass a grey ramp four times brighter than
//! white at its right edge, a `Color` past 1, blurred by an ISF with no
//! format of its own, then shown a quarter as bright by a third: the ramp
//! from black to white. The blur renders in what it reads, floats past 1,
//! so the overshoot crosses it kept: were the blur to render in 8 bits, the
//! ramp would stop a quarter of the way, a flat dark grey beyond.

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
const BRIGHT_RAMP: SceneId = SceneId::from_raw(1);
const BLUR: SceneId = SceneId::from_raw(2);
const QUARTER: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let ramp = ui_node(
        "bright ramp",
        UiNodeKind::Scene(PlacedScene::new(BRIGHT_RAMP)),
    );
    let blur = ui_node("blur", UiNodeKind::Scene(PlacedScene::new(BLUR)));
    let quarter = ui_node("quarter", UiNodeKind::Scene(PlacedScene::new(QUARTER)));
    let image = ui_node("image", UiNodeKind::Output(image_output()?));
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![ramp, blur, quarter, image],
        connections: vec![
            wire(0, "image", 1, "input_image")?,
            wire(1, "image", 2, "input_image")?,
            wire(2, "image", 3, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The ISFs beside the test, as a project copies them from the library.
fn scenes() -> Result<Scenes> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/graph/overshoot_through_isf_blur");
    let mut scenes = Scenes::new();
    for (id, name) in [
        (BRIGHT_RAMP, "bright_ramp"),
        (BLUR, "blur"),
        (QUARTER, "quarter"),
    ] {
        let source = SceneCopySource::read(&folder.join(format!("{name}.fs")))?;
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
