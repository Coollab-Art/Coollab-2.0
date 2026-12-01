//! A Disk Brick wired into an ISF tinting its image, into an image Output: the ISF reads a stored
//! image, so the Disk is baked into one at its input, drawn as a colour since the ISF reads
//! colours. The picture: an orange disk on transparent, centred, half the image's height across
//! (the Disk's default radius, 0.5, in a frame 2 high) - the white the Disk is drawn in, tinted -
//! its edge antialiased over one pixel.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{BrickText, GRAPH_UI_NODE_PIN, OutputDeclaration, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{LeafType, SlotId, SlotPath, SlotType};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const DISK: SceneId = SceneId::from_raw(1);
const TINT: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let disk = ui_node("disk", UiNodeKind::Scene(PlacedScene::new(DISK)));
    let tint = ui_node("tint", UiNodeKind::Scene(PlacedScene::new(TINT)));
    let image = ui_node("image", UiNodeKind::Output(image_output()?));
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![disk, tint, image],
        connections: vec![
            wire(0, "main", 1, "input_image")?,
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

/// The Brick and the ISF beside the test, read as a project copies them.
fn scenes() -> Result<Scenes> {
    let folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/coollab_tests/bricks/disk_into_isf");
    let mut scenes = Scenes::new();
    let disk = BrickText::read(&folder.join("disk.clbbrick"))?;
    scenes.insert_keeping_compiles(Scene::from_source(
        DISK,
        "disk",
        SceneHashes::of_whole_source(utils::stable_hash(&disk.text)),
        disk.with_modules(SharedModuleResolver::none()),
    ));
    let tint = SceneCopySource::read(&folder.join("tint.fs"))?;
    scenes.insert_keeping_compiles(Scene::from_source(
        TINT,
        "tint",
        SceneHashes::of_whole_source(tint.version_hash()),
        tint.with_modules(SharedModuleResolver::none()),
    ));
    Ok(scenes)
}

fn image_output() -> Result<OutputDeclaration> {
    Ok(OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::Leaf(LeafType::COLOR_IMAGE),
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
