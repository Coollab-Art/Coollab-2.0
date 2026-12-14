//! What the scenes hearing the audio give, over the WAV the tests hear in place of a microphone
//! (`test-audio/README.md`): a kick every half second, under a sine sweeping up on the left and
//! down on the right. The built-in Spectrum and Waveform, plotted, and drawn by the shipped Bars
//! and Line; and an Audio Levels band, rising with each kick.

use crate::Result;
use crate::coollab_tests;
use crate::coollab_tests::{Project, add_shipped_brick, image_output_node, ui_node, wire};
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::gpu_helpers::DRAWN_FUNCTION_INPUT;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{BuiltInSource, DrawnBy, GRAPH_UI_NODE_PIN, PlacedScene, UiNodeKind};
use coollab_scenes::SceneCopySource;
use scene_format::{Scene, SceneHashes, SceneId, Scenes};

coollab_tests!(
    bars_of_the_spectrum,
    bars_of_the_waveform,
    levels_over_the_kicks,
    line_of_the_spectrum,
    line_of_the_waveform,
    spectrum_plotted,
    waveform_plotted,
);

const ROOT: SceneId = SceneId::from_raw(0);
const HEARD: SceneId = SceneId::from_raw(1);
const DRAWING: SceneId = SceneId::from_raw(2);

/// What hears the audio: a built-in scene, by its id, and its output.
#[derive(Clone, Copy)]
enum Heard {
    Spectrum,
    Waveform,
}

impl Heard {
    fn built_in_id(self) -> &'static str {
        match self {
            Self::Spectrum => "audio.spectrum",
            Self::Waveform => "audio.waveform",
        }
    }

    fn output(self) -> &'static str {
        match self {
            Self::Spectrum => coollab_formats::SPECTRUM_OUTPUT,
            Self::Waveform => "waveform",
        }
    }

    /// The built-in scene, as a project copies it, as the scene [`HEARD`].
    fn scene(self) -> Scene {
        let source = SceneCopySource::BuiltIn(BuiltInSource {
            id: self.built_in_id().to_owned(),
        });
        Scene::from_source(
            HEARD,
            self.built_in_id(),
            SceneHashes::of_whole_source(source.version_hash()),
            source.with_modules(SharedModuleResolver::none()),
        )
    }
}

/// `heard` wired into the built-in Plot, which is previewed.
fn plotted(heard: Heard) -> Result<Project> {
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(heard.scene());
    scenes.insert_keeping_compiles(DrawnBy::Plot.scene(DRAWING));
    Ok(Project {
        graph: UiGraph::new(
            ROOT,
            vec![
                ui_node("heard", UiNodeKind::Scene(PlacedScene::new(HEARD))),
                ui_node("plot", UiNodeKind::Scene(PlacedScene::new(DRAWING))),
            ],
            vec![wire(0, heard.output(), 1, DRAWN_FUNCTION_INPUT)?],
        ),
        shown: UiNodeIndex(1),
        scenes,
        authored: Authored::default(),
    })
}

/// `heard` wired into the shipped Brick `brick`, drawing it as a shape, shown through an image
/// Output.
fn drawn_by(heard: Heard, brick: &str) -> Result<Project> {
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(heard.scene());
    add_shipped_brick(&mut scenes, DRAWING, brick)?;
    Ok(Project {
        graph: UiGraph::new(
            ROOT,
            vec![
                ui_node("heard", UiNodeKind::Scene(PlacedScene::new(HEARD))),
                ui_node(brick, UiNodeKind::Scene(PlacedScene::new(DRAWING))),
                image_output_node()?,
            ],
            vec![
                wire(0, heard.output(), 1, "f")?,
                wire(1, "main", 2, GRAPH_UI_NODE_PIN)?,
            ],
        ),
        shown: UiNodeIndex(2),
        scenes,
        authored: Authored::default(),
    })
}
