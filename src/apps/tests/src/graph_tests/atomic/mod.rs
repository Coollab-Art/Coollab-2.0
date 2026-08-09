//! Atomic Graph tests: each test exercises one runtime node in
//! isolation (or with just enough scaffolding to feed it data). Combined-
//! feature tests go in `../complex/` instead.

use crate::graph_tests;

graph_tests!(
    aliased_image_copy,
    decode_image,
    flat_color,
    load_image,
    load_image_from_variable,
    resize_image,
    resize_image_fixed,
    frame_history_delay,
    frame_history_difference,
);
