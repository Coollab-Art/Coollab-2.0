//! `pile`'s particles four seconds along: settled at the bottom of their box, piled up rather
//! than passing through each other.

use super::pile::{PILE, Settled, read_back_particles, verify_settled};
use crate::Result;
use crate::run_tests::CheckRun;
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(&PILE)
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    verify_settled(
        run,
        &PILE,
        &Settled {
            // 0.19 measured: four passes a step leave a pile a few particles high a little
            // sunk into itself.
            overlap: 0.3,
            // -0.70 measured: three rows or so above the floor's -0.9. Compare
            // `pile_in_one_pass_settles`, which sinks lower.
            height: (-0.73, -0.67),
            // 0.003 measured: only the pushes between neighbours still move them.
            moved: 0.006,
        },
    )
}
