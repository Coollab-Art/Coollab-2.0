//! What the scenes hearing the audio give, over the WAV the tests hear in place of a microphone
//! (`test-audio/README.md`): a kick every half second, under a sine sweeping up on the left and
//! down on the right. The built-in Spectrum and Waveform, plotted, and drawn by the shipped Bars
//! and by Function to Curve then Curve to Shape; and an Audio Levels band, rising with each kick.

use crate::Result;
use crate::coollab_tests;
use crate::coollab_tests::{
    Project, add_shipped_brick, image_output_node, ui_node, wire, with_bridge_copies,
};
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use compiler::gpu_helpers::DRAWN_FUNCTION_INPUT;
use coollab_formats::ui_graph::{UiGraph, UiNodeIndex};
use coollab_formats::{
    BuiltInScene, BuiltInSource, DrawnBy, GRAPH_UI_NODE_PIN, PlacedScene, SPECTRUM_OUTPUT,
    StoredKind, WAVEFORM_OUTPUT, spectrum_built_in, waveform_built_in,
};
use coollab_scenes::SceneCopySource;
use scene_format::{Scene, SceneHashes, SceneId, Scenes};

coollab_tests!(
    bars_of_the_spectrum,
    bars_of_the_waveform,
    curve_of_the_spectrum {
        test_by_hand,
        test_straight
    },
    curve_of_the_waveform,
    levels_over_the_kicks,
    spectrum_plotted,
    waveform_plotted,
);

const ROOT: SceneId = SceneId::from_raw(0);
const HEARD: SceneId = SceneId::from_raw(1);
const DRAWING: SceneId = SceneId::from_raw(2);

/// What hears the audio: a built-in scene, and its output.
#[derive(Clone, Copy)]
enum Heard {
    Spectrum,
    Waveform,
}

impl Heard {
    fn built_in(self) -> &'static BuiltInScene {
        match self {
            Self::Spectrum => spectrum_built_in(),
            Self::Waveform => waveform_built_in(),
        }
    }

    fn output(self) -> &'static str {
        match self {
            Self::Spectrum => SPECTRUM_OUTPUT,
            Self::Waveform => WAVEFORM_OUTPUT,
        }
    }

    /// The built-in scene, as a project copies it, as the scene [`HEARD`].
    fn scene(self) -> Scene {
        let id = self.built_in().id;
        let source = SceneCopySource::BuiltIn(BuiltInSource { id: id.to_owned() });
        Scene::from_source(
            HEARD,
            id,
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
                ui_node("heard", StoredKind::Scene(PlacedScene::new(HEARD))),
                ui_node("plot", StoredKind::Scene(PlacedScene::new(DRAWING))),
            ],
            vec![wire(0, heard.output(), 1, DRAWN_FUNCTION_INPUT)?],
        ),
        shown: UiNodeIndex(1),
        scenes,
        authored: Authored::default(),
    })
}

/// `heard` wired straight into an image Output: drawn through the scenes its wire goes through.
fn drawn_straight(heard: Heard) -> Result<Project> {
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(heard.scene());
    let nodes = vec![
        ui_node("heard", StoredKind::Scene(PlacedScene::new(HEARD))),
        image_output_node()?,
    ];
    with_bridge_copies(Project {
        graph: UiGraph::new(
            ROOT,
            nodes,
            vec![wire(0, heard.output(), 1, GRAPH_UI_NODE_PIN)?],
        ),
        shown: UiNodeIndex(1),
        scenes,
        authored: Authored::default(),
    })
}

/// `heard` drawn as a shape by the shipped Bricks `bricks`, each a Brick's name and the input the
/// one before it, or `heard` for the first, is wired into, shown through an image Output.
fn drawn_by(heard: Heard, bricks: &[(&str, &str)]) -> Result<Project> {
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(heard.scene());
    let mut nodes = vec![ui_node("heard", StoredKind::Scene(PlacedScene::new(HEARD)))];
    let mut connections = Vec::new();
    for (index, (brick, input)) in bricks.iter().enumerate() {
        let scene = SceneId::from_raw(DRAWING.raw() + index as u64);
        add_shipped_brick(&mut scenes, scene, brick)?;
        nodes.push(ui_node(brick, StoredKind::Scene(PlacedScene::new(scene))));
        let output = if index == 0 { heard.output() } else { "main" };
        connections.push(wire(index, output, index + 1, input)?);
    }
    let image = nodes.len();
    nodes.push(image_output_node()?);
    connections.push(wire(image - 1, "main", image, GRAPH_UI_NODE_PIN)?);
    Ok(Project {
        graph: UiGraph::new(ROOT, nodes, connections),
        shown: UiNodeIndex(image),
        scenes,
        authored: Authored::default(),
    })
}
