//! A Disk Brick wired into an Outline Brick, into an image Output: the Disk, a shape, is lifted
//! into the Outline's shape, a role input of one signed distance, which the Outline's code reads
//! at the position it is computed at, and the Outline, a shape then, is drawn where the Output
//! reads a colour - white inside, transparent outside, its edge antialiased over one pixel. The picture: a
//! white ring on transparent, centred, half the image's height across (the Disk's default radius,
//! 0.5, in a frame 2 high), a tenth of it thick (the Outline's default thickness), each of its
//! edges one partly covered pixel wide.
//!
//! Its sources: the Disk wired into the Outline, and the Outline alone, whose unwired shape input,
//! a role input, places its type's default function, the project's copy of `coollab::Disk` - this
//! Disk, at its default radius - so both render the same ring.

use crate::Result;
use crate::coollab_tests::Project;
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::ir::UpdateRate;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{BrickText, GRAPH_UI_NODE_PIN, OutputDeclaration, PlacedScene, UiNodeKind};
use runtime::NodeId;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{LeafType, SlotId, SlotPath, SlotType};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

const ROOT: SceneId = SceneId::from_raw(0);
const DISK: SceneId = SceneId::from_raw(1);
const OUTLINE: SceneId = SceneId::from_raw(2);

pub fn test_wired() -> Result<Project> {
    let disk = ui_node("disk", UiNodeKind::Scene(PlacedScene::new(DISK)));
    let outline = ui_node("outline", UiNodeKind::Scene(PlacedScene::new(OUTLINE)));
    let image = ui_node("image", UiNodeKind::Output(image_output()?));
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![disk, outline, image],
        connections: vec![
            wire(0, "main", 1, "shape")?,
            wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

pub fn test_unwired() -> Result<Project> {
    let outline = ui_node("outline", UiNodeKind::Scene(PlacedScene::new(OUTLINE)));
    let image = ui_node("image", UiNodeKind::Output(image_output()?));
    let graph = UiGraph {
        scene: ROOT,
        nodes: vec![outline, image],
        connections: vec![wire(0, "main", 1, GRAPH_UI_NODE_PIN)?],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(1),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The Bricks beside the test, read as a project copies them: the Outline's unwired shape input
/// places the Disk, as the Disk copied into the project when the Outline was placed is.
fn scenes() -> Result<Scenes> {
    let folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/coollab_tests/bricks/outlined_disk");
    let mut scenes = Scenes::new();
    let outline_defaults = BTreeMap::from([(SlotId::new("shape")?, DISK)]);
    for (id, name, defaults) in [
        (DISK, "disk", BTreeMap::new()),
        (OUTLINE, "outline", outline_defaults),
    ] {
        let source = BrickText::read(&folder.join(format!("{name}.clbbrick")))?;
        let scene = Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(utils::stable_hash(&source.text)),
            source.with_modules(SharedModuleResolver::none()),
        );
        scenes.insert_keeping_compiles(scene.resolving_defaults_to(defaults));
    }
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
