//! A neighbour grid over a hundred thousand particles, read by a force, for the benchmark to time
//! (`cargo bench -p tests`, `guidelines/profiling.md`) against this group's budgets, apart from the
//! sort's and the constraints' so a change to one never hides in another's tolerance. In an
//! `_extras` group: heavy on a software GPU, so out of the everyday run.

use crate::graph_tests;

graph_tests!(neighbor_grid);
