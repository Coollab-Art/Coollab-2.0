//! Work at the scale whose speed is its point, for the benchmark to time (`cargo bench -p tests`,
//! `guidelines/profiling.md`) against this group's budgets: a GPU sort of a million keys, and a
//! neighbour grid over a hundred thousand particles. In an `_extras` group: heavy on a software
//! GPU, so out of the everyday run.

use crate::graph_tests;

graph_tests!(neighbour_grid, sorted_keys,);
