//! A ball dropped from 1.4 above the floor of a Bounce in Bounds at 80% bounciness, under Gravity:
//! it keeps 80% of its speed as it bounces, so it rises back to 64% of the height it fell from.
//! The bounce is on the velocity the step derived from where the floor kept the ball, so a
//! velocity counting the floor's push too would throw it higher.

use super::{
    DROPPED_FROM, FLOOR, falling_ball, heights_until, highest_after_landing, read_back_particles,
};
use crate::run_tests::CheckRun;
use crate::{Result, verify};
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(|graph| falling_ball(graph, 0.8))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    // It lands around frame 58 and is at its apex around frame 104, landing again past 140.
    let heights = heights_until(run, 140)?;
    // Until it lands again, a fall from its apex as long as the rise to it.
    let apex = highest_after_landing(&heights)?;
    let kept = (apex - FLOOR) / (DROPPED_FROM - FLOOR);
    // 0.8 squared: 0.64, less what a step's length loses at the floor.
    verify!(
        (0.55..=0.72).contains(&kept),
        "the ball rose back to {kept:.3} of the height it fell from, expected about 0.64"
    );
    Ok(())
}
