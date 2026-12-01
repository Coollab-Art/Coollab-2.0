//! An HDR photo, `Radiance`, through a graph scene that gives its Image Input
//! back from its Image Output, then the root's Image Output. The child's
//! image input and output take any colour, bound to what is wired into the
//! UiNode placing it: placed with `Radiance`, it gives `Radiance`, which the
//! root tonemaps (ACES fitted) as it does the photo on its own, the bright
//! sky keeping its gradient - the picture `conversion/tonemapped_hdr_image`
//! makes with the conversion spelled out. A child declaring `Color` would show
//! it untonemapped, its sky burnt out to white.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{
    GRAPH_UI_NODE_PIN, GraphScene, InputDeclaration, OutputDeclaration, PlacedScene, UiNodeKind,
};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{EditingSpec, SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const PHOTO: SceneId = SceneId::from_raw(1);
const CHILD: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let child = UiGraph {
        scene: CHILD,
        nodes: vec![
            ui_node("source", UiNodeKind::Input(image_input()?)),
            ui_node("child image", UiNodeKind::Output(image_output()?)),
        ],
        connections: vec![wire(0, GRAPH_UI_NODE_PIN, 1, GRAPH_UI_NODE_PIN)?],
    };
    let root = UiGraph {
        scene: ROOT,
        nodes: vec![
            ui_node("photo", UiNodeKind::Scene(PlacedScene::new(PHOTO))),
            ui_node("child", UiNodeKind::Scene(PlacedScene::new(CHILD))),
            ui_node("image", UiNodeKind::Output(image_output()?)),
        ],
        connections: vec![
            wire(0, "image", 1, "source")?,
            wire(1, "image", 2, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph: root,
        shown: UiNodeIndex(2),
        scenes: scenes(child)?,
        authored: Authored::default(),
    })
}

/// The photo, as a project copies it from the library - the model tests'
/// own, which `conversion/tonemapped_hdr_image` reads too - and the child
/// graph.
fn scenes(child: UiGraph) -> Result<Scenes> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/model_tests/spruit_sunrise_1k_HDR.hdr");
    let source = SceneCopySource::read(&path)?;
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(Scene::from_source(
        PHOTO,
        "photo",
        SceneHashes::of_whole_source(source.version_hash()),
        source.with_modules(SharedModuleResolver::none()),
    ));
    let child = GraphScene::new(child, scenes.clone());
    scenes.insert_keeping_compiles(Scene::from_source(
        CHILD,
        "child",
        SceneHashes::of_whole_source(0),
        child,
    ));
    Ok(scenes)
}

fn image_input() -> Result<InputDeclaration> {
    Ok(InputDeclaration {
        id: SlotId::new("source")?,
        label: "source".to_owned(),
        slot_type: SlotType::RADIANCE_IMAGE,
        editing_spec: EditingSpec::default(),
        archetype_part: None,
    })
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
