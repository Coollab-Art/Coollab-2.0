//! Graph tests of Shadertoy shaders reading images: what their channels
//! accept, and what their passes render in. The Shadertoy test kind
//! (`src/shadertoy_tests/`) covers the shaders that read no image.

use crate::graph_tests;

graph_tests!(sixteen_bits_through_blur);
