//! `pile_in_one_pass`'s particles four seconds along: in their box, but sunk into themselves,
//! lower than `pile_settles`' and overlapping deeper, since one pass a step resolves only part of
//! what pushes each particle.

use super::pile::{Settled, read_back_particles, verify_settled};
use super::pile_in_one_pass::PILE_IN_ONE_PASS;
use crate::Result;
use crate::run_tests::CheckRun;
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(&PILE_IN_ONE_PASS)
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    verify_settled(
        run,
        &PILE_IN_ONE_PASS,
        &Settled {
            // 0.63 measured, over three times `pile_settles`'.
            overlap: 0.8,
            // -0.77 measured: below `pile_settles`' bounds.
            height: (-0.80, -0.74),
            // 0.016 measured: the pushes it never resolves keep it jittering.
            moved: 0.03,
        },
    )
}
