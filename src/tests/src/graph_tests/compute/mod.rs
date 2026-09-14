//! Compute passes: `DtnAllInOneComputePass` reflecting a compute shader and
//! dispatching it into the storage textures it allocates.

use crate::graph_tests;

graph_tests!(invert_image, write_gradient);
