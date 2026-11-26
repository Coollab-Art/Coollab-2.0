//! A neighbor grid over a hundred thousand particles, for the benchmark to time (`cargo bench -p
//! tests`, `guidelines/profiling.md`) against this group's budgets, apart from the sort's so a
//! change to one never hides in the other's tolerance. In an `_extras` group: heavy on a
//! software GPU, so out of the everyday run.

use crate::graph_tests;

graph_tests!(neighbor_grid);
