//! Atomic Graph tests: each test exercises one runtime node in
//! isolation (or with just enough scaffolding to feed it data). GPU-pipeline
//! features go in `../renderer_3d/`. This group is a split by *tier*; a group
//! named for a subject area (`../text/`) holds both tiers instead, which is the
//! shape to prefer for a new one.

use crate::graph_tests;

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
