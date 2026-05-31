//! Complex runtime graph tests: each test wires together several runtime
//! nodes to exercise interactions (chained passes, switcher subgraphs,
//! audio-into-shader pipelines, etc.). Single-feature tests go in
//! `../atomic/` instead.

use crate::runtime_graph_tests;

runtime_graph_tests!();
