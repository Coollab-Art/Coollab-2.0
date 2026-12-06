//! A single-pass ISF, two by two tiles each a red-green ramp of its coordinates (from
//! `gl_FragCoord` over `RENDERSIZE`) and as blue as its `blue` input's default, read by a Brick
//! zooming it out by 2, into an image Output. The ISF is a function of a position, composed into
//! the Brick's shader and evaluated past its own frame: the picture holds four by four tiles,
//! sharp, filling the image. Were the ISF an image baked at the render size, the zoomed out
//! picture would hold its two by two tiles in its middle half only, its edge texels smeared
//! around them.

use crate::Result;
use crate::coollab_tests::{Project, copied_scene};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiConnection, UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, OutputDeclaration, PlacedScene, UiNodeKind};
use runtime::NodeId;
use scene_format::{SceneId, Scenes};
use slots::{LeafType, SlotId, SlotType};

const TILES: SceneId = SceneId::from_raw(1);
const ZOOMED_OUT: SceneId = SceneId::from_raw(2);

pub fn test() -> Result<Project> {
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(copied_scene(
        TILES,
        "src/coollab_tests/bricks/isf_read_by_a_brick/tiles.fs",
    )?);
    scenes.insert_keeping_compiles(copied_scene(
        ZOOMED_OUT,
        "src/coollab_tests/bricks/isf_read_by_a_brick/zoomed_out.clbbrick",
    )?);
    let image = OutputDeclaration {
        id: SlotId::new("image")?,
        label: "image".to_owned(),
        slot_type: SlotType::Leaf(LeafType::COLOR_IMAGE),
        archetype_part: None,
    };
    let graph = UiGraph {
        scene: SceneId::from_raw(0),
        nodes: vec![
            ui_node("tiles", UiNodeKind::Scene(PlacedScene::new(TILES))),
            ui_node(
                "zoomed out",
                UiNodeKind::Scene(PlacedScene::new(ZOOMED_OUT)),
            ),
            ui_node("image", UiNodeKind::Output(image)),
        ],
        connections: vec![
            UiConnection::new(UiNodeIndex(0), "image", UiNodeIndex(1), "image")?,
            UiConnection::new(UiNodeIndex(1), "main", UiNodeIndex(2), GRAPH_UI_NODE_PIN)?,
        ],
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(2),
        scenes,
        authored: Authored::default(),
    })
}

fn ui_node(label: &str, kind: UiNodeKind) -> UiNode {
    UiNode::new(NodeId::new(0, utils::stable_hash(label)), label, kind)
}
