//! A scene made from the Image transition template, shown on its own: its From and To Inputs
//! fade halfway through an ISF into its Output. Nothing feeds them, so each gives the image its
//! input places while nothing is wired into it, as the scene placed would - a Checkerboard and a
//! Radial Gradient - and the picture is `unwired_isf_transition`'s: the Checkerboard's squares
//! under a gradient black at the centre and white past a circle the image's height across.

use crate::Result;
use crate::coollab_tests::{Project, shipped_brick, ui_node, wire};
use crate::test_definition::Authored;
use compiler::SharedModuleResolver;
use coollab_formats::ui_graph::{UiGraph, UiNode, UiNodeIndex};
use coollab_formats::{GRAPH_UI_NODE_PIN, GraphTemplate, PlacedScene, StoredKind, UiNodeKind};
use coollab_scenes::SceneCopySource;
use scene_format::{FileFormat, Scene, SceneHashes, SceneId, Scenes};
use slots::ArchetypePart;
use std::collections::BTreeMap;
use std::path::Path;

const TRANSITION: SceneId = SceneId::from_raw(0);
const FADE: SceneId = SceneId::from_raw(1);
const CHECKERBOARD: SceneId = SceneId::from_raw(2);
const RADIAL_GRADIENT: SceneId = SceneId::from_raw(3);

pub fn test() -> Result<Project> {
    let mut nodes: Vec<UiNode> = (GraphTemplate::ImageTransition.ui_nodes().into_iter())
        .map(|kind: UiNodeKind| {
            let label = kind.archetype_part().map_or("?", ArchetypePart::label);
            ui_node(label, kind.to_stored())
        })
        .collect();
    let at = |part: ArchetypePart| {
        (nodes.iter())
            .position(|node| node.kind.archetype_part() == Some(part))
            .expect("the template places every part")
    };
    let from = at(ArchetypePart::TransitionFrom);
    let to = at(ArchetypePart::TransitionTo);
    let output = at(ArchetypePart::TransitionOutput);
    let fade = nodes.len();
    nodes.push(ui_node("fade", StoredKind::Scene(PlacedScene::new(FADE))));
    let wires = vec![
        wire(from, GRAPH_UI_NODE_PIN, fade, "start_image")?,
        wire(to, GRAPH_UI_NODE_PIN, fade, "end_image")?,
        wire(fade, "image", output, GRAPH_UI_NODE_PIN)?,
    ];
    let graph = UiGraph {
        owned_entry_copies: BTreeMap::from([
            ("coollab::Checkerboard".parse()?, CHECKERBOARD),
            ("coollab::Radial Gradient".parse()?, RADIAL_GRADIENT),
        ]),
        ..UiGraph::new(TRANSITION, nodes, wires)
    };
    Ok(Project {
        graph,
        shown: UiNodeIndex(output),
        scenes: scenes()?,
        authored: Authored::default(),
    })
}

/// `unwired_isf_transition`'s ISF, and the shipped Checkerboard and Radial Gradient the scene's
/// defaults resolve to, as a project copies them from the library.
fn scenes() -> Result<Scenes> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/coollab_tests/graph/unwired_isf_transition/fade.fs");
    let source = SceneCopySource::read(&path)?;
    let fade = Scene::from_source(
        FADE,
        "fade",
        SceneHashes::of_whole_source(source.version_hash()),
        source.with_modules(SharedModuleResolver::none()),
    );
    let mut scenes = Scenes::new();
    scenes.insert_keeping_compiles(fade);
    scenes.insert_keeping_compiles(shipped_brick(CHECKERBOARD, "Checkerboard")?);
    scenes.insert_keeping_compiles(shipped_brick(RADIAL_GRADIENT, "Radial Gradient")?);
    Ok(scenes)
}
