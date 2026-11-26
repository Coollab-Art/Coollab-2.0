//! Particle Collision over a hundred thousand particles, for the benchmark to time (`cargo bench -p
//! tests`, `guidelines/profiling.md`) against this group's budgets, apart from the grid's so a
//! change to the constraints never hides in the grid's tolerance, nor the other way round. In an
//! `_extras` group: heavy on a software GPU, so out of the everyday run.

use crate::graph_tests;

graph_tests!(collision);
