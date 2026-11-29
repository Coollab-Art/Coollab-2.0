//! Compute passes: `HirAllInOneComputePass` reflecting a compute shader and
//! dispatching it into the storage textures and buffers its pins carry.

use crate::graph_tests;

graph_tests!(
    accumulate_buffer,
    invert_image,
    particles,
    splat_onto_image,
    write_gradient
);
