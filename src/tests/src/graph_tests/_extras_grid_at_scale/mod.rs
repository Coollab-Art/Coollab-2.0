//! Neighbor grids over a hundred thousand particles, for the benchmark to time (`cargo bench -p
//! tests`, `guidelines/profiling.md`) against this group's budgets, apart from the sort's so a
//! change to one never hides in the other's tolerance: one a force reads (`neighbor_grid`), one
//! the constraints read, iterated (`collision`). In an `_extras` group: heavy on a software GPU, so
//! out of the everyday run.

use crate::graph_tests;

graph_tests!(collision, neighbor_grid);
