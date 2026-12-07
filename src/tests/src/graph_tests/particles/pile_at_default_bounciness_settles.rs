//! `pile_at_default_bounciness`'s particles four seconds along: settled as `pile`'s do, the
//! bounces of the first landings long gone, piled up rather than passing through each other.

use super::pile::{Settled, read_back_particles, verify_settled};
use super::pile_at_default_bounciness::PILE_AT_DEFAULT_BOUNCINESS;
use crate::Result;
use crate::run_tests::CheckRun;
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(&PILE_AT_DEFAULT_BOUNCINESS)
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    verify_settled(
        run,
        &PILE_AT_DEFAULT_BOUNCINESS,
        // `pile_settles`' bounds: the bounces change nothing once it settled.
        &Settled {
            // 0.15 measured.
            overlap: 0.3,
            // -0.70 measured.
            height: (-0.73, -0.67),
            // 0.0025 measured.
            moved: 0.006,
        },
    )
}
