//! The node graph format: a graph scene's own UiNodes, a graph scene placed in
//! another, and the implicit map of a Table over a UiNode taking one value.

use crate::coollab_tests;

coollab_tests!(
    implicit_map,
    input_value_output,
    placed_graph_scene,
    time_from_the_placing_graph
);
