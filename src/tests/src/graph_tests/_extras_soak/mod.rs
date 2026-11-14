//! Soaks (`run_tests/soak.rs`): long runs with things changing on a script,
//! which must leave what the runtime holds no bigger in their second half than
//! in their first. In an `_extras` group: minutes, so out of the everyday run.

use crate::graph_tests;

graph_tests!(switching_scenes,);
