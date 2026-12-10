//! `pile_in_one_pass`'s particles four seconds along: in their box, but sunk into themselves,
//! lower than `pile_settles`' and overlapping deeper, since one pass a step resolves only part of
//! what pushes each particle.

use super::pile::{SettledBounds, particles, verify_settled};
use super::pile_in_one_pass::PILE_IN_ONE_PASS;
use super::read_back_particles;
use crate::Result;
use crate::run_tests::CheckRun;
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(|graph| particles(graph, &PILE_IN_ONE_PASS))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    verify_settled(
        run,
        PILE_IN_ONE_PASS.shape,
        &SettledBounds {
            // 0.86 to 0.91 measured, three times `pile_settles`': on the floor, by its corner,
            // the wall pushing back what the one pass pushed apart.
            max_overlap_fraction: 1.0,
            // -0.79 measured: below `pile_settles`' bounds.
            mean_height_range: (-0.83, -0.76),
            // 0.0085 measured: the pushes it never resolves keep it jittering.
            max_distance_per_frame: 0.03,
        },
    )
}
