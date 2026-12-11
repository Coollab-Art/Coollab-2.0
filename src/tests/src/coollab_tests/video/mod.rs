//! The video file format: a clip of a frame counter (`test-videos/`) placed as a project copies
//! it, into an image Output - its frames at the time it inherits, what it shows past its end,
//! and how few frames it decodes to start far into it.

use crate::Result;
use crate::coollab_tests;
use super::{Project, copied_scene, image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind};
use runtime::ValueKey;
use runtime::operations::prelude::VideoEnding;
use scene_format::{SceneId, Scenes};
use slots::prelude::{EnumValue, Value};
use slots::{EnumValueBridge, SlotId, SlotPath};

coollab_tests!(
    video_far_start,
    video_frames,
    video_frames_from_mp4,
    video_held_past_its_end,
    video_looped_past_its_end,
    video_transparent_past_its_end,
);

const ROOT: SceneId = SceneId::from_raw(0);
const VIDEO: SceneId = SceneId::from_raw(1);

/// The clip `file` of `test-videos/`, its ending `ending`, shown through an image Output.
fn video_project(file: &str, ending: VideoEnding) -> Result<Project> {
    let video = ui_node("video", UiNodeKind::Scene(PlacedScene::new(VIDEO)));
    let ending_key = ValueKey::UnwiredNodeInput {
        scene: ROOT,
        node: video.id,
        slot: SlotPath::of_slot(SlotId::new("ending")?),
    };
    let ending = Value::Enum(EnumValue::from_option(
        &VideoEnding::dropdown_options()[VideoEnding::variants()
            .iter()
            .position(|variant| *variant == ending)
            .unwrap()],
    ));
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(copied_scene(VIDEO, &format!("test-videos/{file}"))?);
    Ok(Project {
        graph: UiGraph::new(
            ROOT,
            vec![video, image_output_node()?],
            vec![wire(0, "image", 1, GRAPH_UI_NODE_PIN)?],
        ),
        shown: UiNodeIndex(1),
        scenes,
        authored: Authored {
            values: vec![(ending_key, ending)],
            tables: Default::default(),
        },
    })
}
