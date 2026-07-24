//! Atomic IrnGraph tests: each test exercises one runtime node in
//! isolation (or with just enough scaffolding to feed it data). Combined-
//! feature tests go in `../complex/` instead.

use crate::irgraph_tests;

irgraph_tests!(
    aliased_image_copy,
    flat_color,
    load_image,
    load_image_from_variable,
    resize_image,
    resize_image_fixed,
    frame_history_delay,
    frame_history_difference,
    cube_mesh,
    depth_buffer,
    depth_only,
    g_buffer,
    instancing,
    shared_depth_buffer,
);
