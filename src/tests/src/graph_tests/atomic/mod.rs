//! Atomic Graph tests: each test exercises one runtime node in
//! isolation (or with just enough scaffolding to feed it data). GPU-pipeline
//! features go in `../renderer_3d/`. This group is a split by *tier*; a group
//! named for a subject area (`../text/`) holds both tiers instead, which is the
//! shape to prefer for a new one.

use crate::graph_tests;

graph_tests!(
    aliased_image_copy {
        test_cpu_image,
        test_gpu_image,
    },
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
