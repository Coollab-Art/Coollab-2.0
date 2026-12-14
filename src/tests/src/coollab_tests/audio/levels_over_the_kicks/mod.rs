//! The Bass of an Audio Levels wired into the shipped Disk's radius: a white disk, large on the
//! frame just after the kick at 1.5 s, smaller at 1.9 s, the kick faded and the level fallen at the
//! release's pace.

use crate::Result;
use crate::coollab_tests::{Project, add_shipped_brick, image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{AudioBands, GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind};
use scene_format::{SceneId, Scenes};
use utils::OptionExt;

const ROOT: SceneId = SceneId::from_raw(0);
const DISK: SceneId = SceneId::from_raw(1);

pub fn test() -> Result<Project> {
    let bands = AudioBands::default();
    let bass = (bands.bands().get(1))
        .internal_context("Audio Levels has its Bass second")?
        .output_id()?;
    let mut scenes = Scenes::new();
    add_shipped_brick(&mut scenes, DISK, "Disk")?;
    Ok(Project {
        graph: UiGraph::new(
            ROOT,
            vec![
                ui_node("levels", UiNodeKind::AudioLevels(bands)),
                ui_node("disk", UiNodeKind::Scene(PlacedScene::new(DISK))),
                image_output_node()?,
            ],
            vec![
                wire(0, bass.as_str(), 1, "radius")?,
                wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
            ],
        ),
        shown: UiNodeIndex(2),
        scenes,
        authored: Authored::default(),
    })
}
