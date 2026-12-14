//! The shipped Normal blend laying a Checkerboard over a Disk, at half its opacity: where Screen would
//! brighten, Normal covers. The picture: the Checkerboard's squares, a quarter of the image's height
//! wide, half covering the Disk, white, centred, half the image's height across - inside it, the
//! white squares white and the black ones mid grey; outside it, over nothing, the squares half
//! transparent.

use super::{ROOT, pin_key, placing};
use crate::Result;
use crate::coollab_tests::{Project, image_output_node, shipped_brick, wire};
use crate::test_definition::Authored;
use coollab_formats::GRAPH_UI_NODE_PIN;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use scene_format::{SceneId, Scenes};
use slots::prelude::{PercentageValue, Value};

const DISK: SceneId = SceneId::from_raw(1);
const CHECKERBOARD: SceneId = SceneId::from_raw(2);
const NORMAL: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let normal = placing("normal", NORMAL);
    let half = (
        pin_key(&normal, "opacity")?,
        Value::Percentage(PercentageValue(0.5)),
    );
    let graph = UiGraph::new(
        ROOT,
        vec![
            placing("checkerboard", CHECKERBOARD),
            placing("disk", DISK),
            normal,
            image_output_node()?,
        ],
        vec![
            wire(0, "main", 2, "over")?,
            wire(1, "main", 2, "under")?,
            wire(2, "main", 3, GRAPH_UI_NODE_PIN)?,
        ],
    );
    let mut scenes = Scenes::new();
    for (id, name) in [
        (DISK, "Disk"),
        (CHECKERBOARD, "Checkerboard"),
        (NORMAL, "Normal Blend"),
    ] {
        scenes.insert_keeping_compiles(shipped_brick(id, name)?);
    }
    Ok(Project {
        graph,
        shown: UiNodeIndex(3),
        scenes,
        authored: Authored {
            values: vec![half],
            tables: Default::default(),
        },
    })
}
