//! A test Brick glowing by a function of a number computing an sRGB colour without alpha, its
//! `color` called with the distance to the centre, nothing wired into it: it places the default
//! of a function of a number computing a colour, the shipped Color Ramp, which computes its
//! colours premultiplied in the space its own input picks, known only at runtime. Its wire
//! removes their alpha, converting them from that space at runtime, as a value read in it is. The
//! picture: the Color Ramp's default keys, black at the centre brightening through Oklab's even
//! greys into white at the top and bottom edges, a distance of 1, and white beyond, in the
//! corners.

use crate::Result;
use crate::coollab_tests::{
    Project, add_default_function_copies, copied_scene, image_output_node, ui_node, wire,
};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind};
use scene_format::{SceneId, Scenes};

const ROOT: SceneId = SceneId::from_raw(0);
const GLOW: SceneId = SceneId::from_raw(1);

pub fn test() -> Result<Project> {
    let graph = UiGraph::new(
        ROOT,
        vec![
            ui_node("glow", UiNodeKind::Scene(PlacedScene::new(GLOW))),
            image_output_node()?,
        ],
        vec![wire(0, "main", 1, GRAPH_UI_NODE_PIN)?],
    );
    Ok(Project {
        graph,
        shown: UiNodeIndex(1),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// The Brick beside the test, and the copies of the shipped default functions it places, as a
/// project copies them along with it.
fn scenes() -> Result<Scenes> {
    let mut scenes = Scenes::new();
    let glow = copied_scene(
        GLOW,
        "src/coollab_tests/bricks/ramp_into_a_colour_without_alpha/glow.clbbrick",
    )?;
    let copies = add_default_function_copies(&mut scenes, &glow)?;
    scenes.insert_keeping_compiles(glow.with_default_function_copies(copies));
    Ok(scenes)
}
