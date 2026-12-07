//! `pile` in a scene of the Box shape: the same squares, colliding as upright boxes, so they
//! stack in columns rather than roll into the gaps. The second run draws the same images. How the
//! pile settles is `pile_of_boxes_settles`'s to check.

use super::drawn;
use super::pile::{PILE, Pile, particles};
use crate::Result;
use compiler::hir_graph::*;
use compiler::particles::ParticleShape;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(PILE_OF_BOXES.shape, |graph| {
        particles(graph, &PILE_OF_BOXES)
    })
}

/// The same scene again, in the same process: it draws the same images.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(PILE_OF_BOXES.shape, |graph| {
        particles(graph, &PILE_OF_BOXES)
    })
}

pub(crate) const PILE_OF_BOXES: Pile = Pile {
    shape: ParticleShape::Square,
    ..PILE
};
