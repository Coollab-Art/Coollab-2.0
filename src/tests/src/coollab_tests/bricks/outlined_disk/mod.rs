//! A Disk Brick wired into an Outline Brick, into an image Output: the Disk, a shape, is lifted
//! into the Outline's shape, a role input of one signed distance, which the Outline's code reads
//! at the position it is computed at, and the Outline, a shape then, is drawn where the Output
//! reads a colour - white inside, transparent outside, its edge antialiased over one pixel. The picture: a
//! white ring on transparent, centred, half the image's height across (the Disk's default radius,
//! 0.5, in a frame 2 high), a tenth of it thick (the Outline's default thickness), each of its
//! edges one partly covered pixel wide.
//!
//! Its sources: the Disk wired into the Outline; the Outline alone, whose unwired shape input,
//! a role input, places its type's default function, the project's copy of `coollab::Disk` - this
//! Disk, at its default radius; and a graph scene wiring the Disk into its Output of a signed
//! distance, which returns the Disk's function for the graph placing it to compose into the
//! Outline - so all three render the same ring.

use crate::Result;
use crate::coollab_tests::Project;
use crate::coollab_tests::{image_output, ui_node, wire};
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{
    BrickText, GRAPH_UI_NODE_PIN, GraphScene, OutputDeclaration, PlacedScene, UiNodeKind,
};
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::{LeafType, SlotId, SlotType, ValueType};
use std::collections::BTreeMap;
use std::path::Path;

pub(super) const ROOT: SceneId = SceneId::from_raw(0);
pub(super) const DISK: SceneId = SceneId::from_raw(1);
pub(super) const OUTLINE: SceneId = SceneId::from_raw(2);
pub(super) const DISK_GRAPH: SceneId = SceneId::from_raw(3);

pub fn test_wired() -> Result<Project> {
    let disk = ui_node("disk", UiNodeKind::Scene(PlacedScene::new(DISK)));
    let outline = ui_node("outline", UiNodeKind::Scene(PlacedScene::new(OUTLINE)));
    let image = ui_node(
        "image",
        UiNodeKind::Output(image_output(SlotType::Leaf(
            LeafType::COLOR_OF_A_POSITION_2D,
        ))?),
    );
    let graph = UiGraph::new(
        ROOT,
        vec![disk, outline, image],
        vec![
            wire(0, "main", 1, "shape")?,
            wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

pub fn test_unwired() -> Result<Project> {
    let outline = ui_node("outline", UiNodeKind::Scene(PlacedScene::new(OUTLINE)));
    let image = ui_node(
        "image",
        UiNodeKind::Output(image_output(SlotType::Leaf(
            LeafType::COLOR_OF_A_POSITION_2D,
        ))?),
    );
    let graph = UiGraph::new(
        ROOT,
        vec![outline, image],
        vec![wire(0, "main", 1, GRAPH_UI_NODE_PIN)?],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(1),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

pub fn test_through_a_graph_scene() -> Result<Project> {
    let mut scenes = scenes()?;
    let returning_the_disk = UiGraph::new(
        DISK_GRAPH,
        vec![
            ui_node("disk", UiNodeKind::Scene(PlacedScene::new(DISK))),
            ui_node("shape", UiNodeKind::Output(shape_output()?)),
        ],
        vec![wire(0, "main", 1, GRAPH_UI_NODE_PIN)?],
    );
    scenes.insert_keeping_compiles(Scene::from_source(
        DISK_GRAPH,
        "disk graph",
        SceneHashes::of_whole_source(0),
        GraphScene::new(returning_the_disk, scenes.clone()),
    ));
    let disk = ui_node(
        "disk graph",
        UiNodeKind::Scene(PlacedScene::new(DISK_GRAPH)),
    );
    let outline = ui_node("outline", UiNodeKind::Scene(PlacedScene::new(OUTLINE)));
    let image = ui_node(
        "image",
        UiNodeKind::Output(image_output(SlotType::Leaf(
            LeafType::COLOR_OF_A_POSITION_2D,
        ))?),
    );
    let graph = UiGraph::new(
        ROOT,
        vec![disk, outline, image],
        vec![
            wire(0, "shape", 1, "shape")?,
            wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
        ],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes,
        authored: Authored::default(),
    })
}

/// The Bricks beside the test, read as a project copies them: the Outline's unwired shape input
/// places the Disk, as the Disk copied into the project when the Outline was placed is.
pub(super) fn scenes() -> Result<Scenes> {
    let folder =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/coollab_tests/bricks/outlined_disk");
    let mut scenes = Scenes::new();
    let outline_defaults = BTreeMap::from([("coollab::Disk".parse()?, DISK)]);
    for (id, name, defaults) in [
        (DISK, "disk", BTreeMap::new()),
        (OUTLINE, "outline", outline_defaults),
    ] {
        let source = BrickText::read(&folder.join(format!("{name}.clbbrick")))?;
        let scene = Scene::from_source(
            id,
            name,
            SceneHashes::of_whole_source(utils::stable_hash(source.text())),
            source.with_modules(SharedModuleResolver::none()),
        );
        scenes.insert_keeping_compiles(scene.with_resolved_entries(defaults));
    }
    Ok(scenes)
}

pub(super) fn shape_output() -> Result<OutputDeclaration> {
    Ok(OutputDeclaration {
        id: SlotId::new("shape")?,
        label: "shape".to_owned(),
        slot_type: SlotType::Leaf(LeafType::single(ValueType::SignedDistance)),
        archetype_part: None,
    })
}
