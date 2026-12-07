//! `pile_of_boxes`' squares four seconds along: stacked in columns at the bottom of their box,
//! higher than `pile_settles`' disks, which roll into the gaps.

use super::pile::{SettledBounds, particles, verify_settled};
use super::pile_of_boxes::PILE_OF_BOXES;
use super::read_back_particles;
use crate::Result;
use crate::run_tests::CheckRun;
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(|graph| particles(graph, &PILE_OF_BOXES))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    verify_settled(
        run,
        PILE_OF_BOXES.shape,
        &SettledBounds {
            // 0.094 measured: boxes resting flat on each other sink less than disks do.
            max_overlap_fraction: 0.2,
            // -0.57 measured, above `pile_settles`' bounds.
            mean_height_range: (-0.61, -0.53),
            // 0.012 measured: the tall columns still sway.
            max_distance_per_frame: 0.025,
        },
    )
}
