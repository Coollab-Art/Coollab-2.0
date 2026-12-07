//! Atomic Graph tests: each test exercises one runtime node in
//! isolation (or with just enough scaffolding to feed it data). GPU-pipeline
//! features go in `../renderer_3d/`. This group is a split by *tier*; a group
//! named for a subject area (`../text/`) holds both tiers instead, which is the
//! shape to prefer for a new one.

use crate::Result;
use crate::graph_tests;
use compiler::BoundSlots;
use compiler::hir_graph::*;
use compiler::ir::{HirAsImage, UpdateRate};
use compiler::pin::OutputPin;
use isf::IsfSource;
use runtime::operations::prelude::{DataType, DtyColorImage};
use scene_format::{Scene, SceneHashes, SceneId};
use std::collections::BTreeMap;

graph_tests!(
    added_images,
    aliased_image_copy {
        test_cpu_image,
        test_gpu_image,
    },
    bundle_member_of_call,
    event_when,
    fixed_rate_call,
    min_rate_call,
    flat_color_image,
    function_returned_from_a_state,
    load_image {
        test_load_file,
        test_embedded_file,
        test_from_stored_value,
    },
    load_hdr_image,
    load_image_no_file,
    resize_a_function,
    resize_gpu_image,
    resize_image,
    resize_image_fixed,
    state_delay,
    state_difference,
);

/// The image an ISF generator of fragment code `fragment` renders, placed in `graph`: what a test
/// of a state writes, a shader the test is not about. Its function baked at the render size.
pub(super) fn isf_generator_image(
    graph: &mut HirGraph,
    fragment: &str,
) -> Result<OutputPin<DtyColorImage>> {
    let scene = Scene::from_source(
        SceneId::from_raw(1),
        "generator.fs",
        SceneHashes::of_whole_source(1),
        IsfSource {
            fragment: fragment.to_owned(),
            vertex: None,
            files: BTreeMap::new(),
        },
    );
    let (generator, _) =
        scene.place("generator", &BoundSlots::default(), UpdateRate::EveryFrame)?;
    let generator = graph.add_node(generator).output_pin()?;
    let mut image = HirAsImage::at_render_size(DataType::COLOR_IMAGE)?;
    image.image.connect(generator)?;
    graph.add_node(image).try_typed::<DtyColorImage>()
}
