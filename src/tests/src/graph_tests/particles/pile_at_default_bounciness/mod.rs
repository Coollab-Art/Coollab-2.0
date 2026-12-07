//! `pile` on a floor bouncing as Bounce in Bounds does by default, keeping 0.8 of a particle's
//! speed: the particles landing first bounce, but the pile settles all the same, as
//! `pile_at_default_bounciness_settles` checks: Particle Collision changes a particle's velocity
//! once its passes are done, so Bounce in Bounds never bounces a push back as if it were the
//! particle's own speed. The second run draws the same images.

use super::drawn;
use super::pile::{PILE, Pile, particles};
use crate::Result;
use compiler::hir_graph::*;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(PILE_AT_DEFAULT_BOUNCINESS.shape, |graph| {
        particles(graph, &PILE_AT_DEFAULT_BOUNCINESS)
    })
}

/// The same scene again, in the same process: it draws the same images.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(PILE_AT_DEFAULT_BOUNCINESS.shape, |graph| {
        particles(graph, &PILE_AT_DEFAULT_BOUNCINESS)
    })
}

pub(crate) const PILE_AT_DEFAULT_BOUNCINESS: Pile = Pile {
    bounciness: None,
    ..PILE
};
