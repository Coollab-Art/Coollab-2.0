//! A switcher shows a `Color`, whatever its scenes give: an HDR photo,
//! `Radiance`, is tonemapped (ACES fitted) in its scene, as any `Color`
//! reader shows it - the picture the root makes of the photo on its own,
//! `conversion/tonemapped_hdr_image` - while the PNG test pattern, a
//! `Color`, is shown untouched, as `atomic/load_image` shows it.

use crate::Result;
use crate::graph_tests::load_horizontal_pattern;
use compiler::hir_graph::*;
use compiler::image::HirLoadImage;
use compiler::ir::*;
use runtime::operations::prelude::{DtyInteger, FilePixels, WhileHidden};
use runtime::{AuthoredId, Key};
use slots::EditingSpec;
use slots::prelude::*;
use std::path::Path;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let mut switcher = HirSwitcher::new();
    switcher
        .selection
        .connect(graph.add_parameter_with_default::<DtyInteger>(
            "selection",
            Value::Integer(IntegerValue(0)),
            EditingSpec::default(),
        ));
    let [photo, pattern] = [0, 1].map(|counter| AuthoredId::new(0, counter));
    switcher.add_column(photo)?;
    switcher.add_column(pattern)?;
    switcher.add_clip(
        photo,
        Key::of(&0),
        WhileHidden::Resume,
        Box::new(hdr_photo_scene()),
    )?;
    switcher.add_clip(
        pattern,
        Key::of(&1),
        WhileHidden::Resume,
        Box::new(test_pattern_scene()),
    )?;

    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);
    Ok(Box::new(graph))
}

/// The model tests' HDR photo, `Radiance`.
fn hdr_photo_scene() -> HirGraph {
    let mut scene = HirGraph::new();
    let mut photo = HirLoadImage::new();
    photo.pixels = FilePixels::Radiance;
    photo
        .path
        .connect(scene.add_node(HirConstant::new(PathValue::new(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("src/model_tests/spruit_sunrise_1k_HDR.hdr"),
        ))));
    let photo = scene.add_node(photo);
    scene.set_output(photo);
    scene
}

/// The PNG test pattern, a `Color`.
fn test_pattern_scene() -> HirGraph {
    let mut scene = HirGraph::new();
    let pattern = load_horizontal_pattern(&mut scene);
    scene.set_output(pattern);
    scene
}
