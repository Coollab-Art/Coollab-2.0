//! Four million particles reading an image each step, for the benchmark to time (`cargo bench -p
//! tests`, `guidelines/profiling.md`) both ways a rule's kernel can filter a baked image
//! (`compiler::gpu_helpers::ImageFilter`), which chose the default. In an `_extras` group: heavy on
//! a software GPU, so out of the everyday run.

use crate::graph_tests;

graph_tests!(push_by_image {
    test_filtered_by_hand,
    test_filtered_by_hardware
});
