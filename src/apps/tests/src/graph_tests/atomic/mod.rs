//! Atomic Graph tests: each test exercises one runtime node in
//! isolation (or with just enough scaffolding to feed it data). GPU-pipeline
//! features go in `../renderer_3d/`, other combined-feature tests in
//! `../complex/`.

use crate::graph_tests;

graph_tests!(
    aliased_image_copy,
    flat_color_image,
    frame_history_delay,
    frame_history_difference,
    load_image {
        test_load_file,
        test_embedded_file,
        test_from_variable,
    },
    resize_image,
    resize_image_fixed,
);
