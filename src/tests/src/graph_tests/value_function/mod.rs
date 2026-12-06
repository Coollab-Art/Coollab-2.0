//! Graph tests for ValueFunctions: code a consumer splices into its own shader, baked into an
//! image at the root.

use crate::graph_tests;

graph_tests!(
    gradient_through_a_color_map,
    image_past_its_extent,
    soft_disk
);
