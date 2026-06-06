//! Atomic runtime graph tests: each test exercises one runtime node in
//! isolation (or with just enough scaffolding to feed it data). Combined-
//! feature tests go in `../complex/` instead.

use crate::runtime_graph_tests;

runtime_graph_tests!(load_image, resize_image);
