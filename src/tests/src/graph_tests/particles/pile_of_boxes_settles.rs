//! `pile_of_boxes`' squares four seconds along: stacked in columns at the bottom of their box,
//! higher than `pile_settles`' disks, which roll into the gaps.

use super::pile::{Settled, read_back_particles, verify_settled};
use super::pile_of_boxes::PILE_OF_BOXES;
use crate::Result;
use crate::run_tests::CheckRun;
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(&PILE_OF_BOXES)
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    verify_settled(
        run,
        &PILE_OF_BOXES,
        &Settled {
            // 0.094 measured: boxes resting flat on each other sink less than disks do.
            overlap: 0.2,
            // -0.57 measured, above `pile_settles`' bounds.
            height: (-0.61, -0.53),
            // 0.012 measured: the tall columns still sway.
            moved: 0.025,
        },
    )
}
