//! `bounce_keeps_its_bounciness`' ball at 0% bounciness: it stops on the floor it lands on, never
//! rising again. Brought back by the whole depth it went past the floor, as a mirror, it would
//! bounce whatever the bounciness.

use super::bounce_keeps_its_bounciness::{falling_ball, first_landing, heights_until};
use super::{BOX_SIZE, read_back_particles};
use crate::run_tests::CheckRun;
use crate::{Result, verify};
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(|graph| falling_ball(graph, 0.0))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    let heights = heights_until(run, 120)?;
    let landing = first_landing(&heights)?;
    let floor = -0.5 * BOX_SIZE.1;
    let highest = (heights[landing..].iter()).copied().fold(f64::MIN, f64::max);
    // A float's rounding at the floor.
    verify!(
        highest <= floor + 1e-4,
        "the ball rose to {highest:.5} after landing on the floor, at {floor}"
    );
    Ok(())
}
