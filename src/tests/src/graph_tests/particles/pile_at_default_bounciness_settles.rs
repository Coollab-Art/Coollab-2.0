//! `pile_at_default_bounciness`'s particles four seconds along: settled as `pile`'s do, the
//! bounces of the first landings long gone, piled up rather than passing through each other.

use super::pile::{particles, verify_settled};
use super::pile_at_default_bounciness::PILE_AT_DEFAULT_BOUNCINESS;
use super::pile_settles::PILE_SETTLED;
use super::read_back_particles;
use crate::Result;
use crate::run_tests::CheckRun;
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(|graph| particles(graph, &PILE_AT_DEFAULT_BOUNCINESS))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    verify_settled(
        run,
        PILE_AT_DEFAULT_BOUNCINESS.shape,
        // `pile_settles`' bounds: the bounces change nothing once it settled. Measured: 0.13 to
        // 0.17 overlap, -0.70 mean height, 0.0026 moved in a frame.
        &PILE_SETTLED,
    )
}
