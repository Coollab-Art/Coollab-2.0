//! The node graph format: a graph scene's own UiNodes, a graph scene placed in
//! another, what a wire between two scenes does to the colours it carries, the
//! encoding an ISF filter renders in, and what an image input nothing is
//! wired into reads, a scene inside or placed; and a UiNode, or a scene, at a resolution scale.

use crate::coollab_tests;

coollab_tests!(
    converted_size_across_a_call,
    hdr_file_into_isf,
    hdr_file_through_a_graph_scene,
    input_value_output,
    overshoot_between_isfs,
    overshoot_through_isf_blur,
    placed_graph_scene,
    png_into_isf_texture_lod,
    png_through_isf_blur,
    sixteen_bits_through_isf_blur,
    stripes_at_half_resolution {
        test_ui_node_at_half,
        test_scene_at_half
    },
    time_from_the_placing_graph,
    transition_scene_shown_alone,
    unwired_image_input,
    unwired_isf_image_input,
    unwired_isf_transition
);
