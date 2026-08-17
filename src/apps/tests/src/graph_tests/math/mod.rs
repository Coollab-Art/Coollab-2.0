//! Graph tests for math and value processing - not arithmetic only: this is
//! where the value-feedback / damping and interpolation nodes will land too.
//! They snapshot text, since none of them outputs an image.

use crate::graph_tests;

graph_tests!(math_expression);
