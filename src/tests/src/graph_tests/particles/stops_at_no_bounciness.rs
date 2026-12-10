//! `bounce_keeps_its_bounciness`' ball at 0% bounciness: it stops on the floor it lands on, never
//! rising again. Brought back by the whole depth it went past the floor, as a mirror, it would
//! bounce whatever the bounciness.

use super::{FLOOR, falling_ball, heights_until, highest_after_landing, read_back_particles};
use crate::run_tests::CheckRun;
use crate::{Result, verify};
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(|graph| falling_ball(graph, 0.0))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    // It lands around frame 58.
    let heights = heights_until(run, 90)?;
    let highest = highest_after_landing(&heights)?;
    // A float's rounding at the floor.
    verify!(
        highest <= FLOOR + 1e-4,
        "the ball rose to {highest:.5} after landing on the floor, at {FLOOR}"
    );
    Ok(())
}
