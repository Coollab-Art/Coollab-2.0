//! `pile` with its constraints run once a step rather than the four times Particle Collision
//! asks: each particle resolves only part of what pushes it, from above and below at once, so
//! the settled pile sinks into itself, its bottom rows overlapping, as `pile_in_one_pass_settles`
//! checks. The second run draws the same images.

use super::drawn;
use super::pile::{CollisionPasses, PILE, Pile, particles};
use crate::Result;
use compiler::hir_graph::*;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(PILE_IN_ONE_PASS.shape, |graph| {
        particles(graph, &PILE_IN_ONE_PASS)
    })
}

/// The same scene again, in the same process: it draws the same images.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(PILE_IN_ONE_PASS.shape, |graph| {
        particles(graph, &PILE_IN_ONE_PASS)
    })
}

pub(crate) const PILE_IN_ONE_PASS: Pile = Pile {
    collision_passes: CollisionPasses::OnceAStep,
    ..PILE
};
