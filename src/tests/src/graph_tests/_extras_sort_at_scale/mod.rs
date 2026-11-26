//! A GPU sort of a million keys, for the benchmark to time (`cargo bench -p tests`,
//! `guidelines/profiling.md`) against this group's budgets. In an `_extras` group: heavy on a
//! software GPU, so out of the everyday run.

use crate::graph_tests;

graph_tests!(sorted_keys);
