//! `pile`'s particles four seconds along: settled at the bottom of their box, piled up rather
//! than passing through each other.

use super::pile::{PILE, SettledBounds, particles, verify_settled};
use super::read_back_particles;
use crate::Result;
use crate::run_tests::CheckRun;
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(|graph| particles(graph, &PILE))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    verify_settled(run, PILE.shape, &PILE_SETTLED)
}

/// How `pile` settles.
pub(crate) const PILE_SETTLED: SettledBounds = SettledBounds {
    // 0.28 to 0.31 measured, on the floor, where the pile weighs most: four passes a step leave
    // a pile a few particles high a little sunk into itself.
    max_overlap_fraction: 0.4,
    // -0.72 measured: three rows or so above the floor's -0.9. Compare
    // `pile_in_one_pass_settles`, which sinks lower.
    mean_height_range: (-0.75, -0.68),
    // 0.003 measured: only the pushes between neighbours still move them.
    max_distance_per_frame: 0.006,
};
