//! `collision_in_a_pool`'s disks two and a half seconds along, the pile in its steady state: as
//! many disks born as die of age, all in their box, piled up rather than lying all on the floor.
//! Not how deep they overlap: the disks just born, at the spray's origin, are still parting.

use super::BOX_SIZE;
use super::collision_in_a_pool::particles;
use super::read_back_particles;
use crate::Result;
use crate::particle_properties::Particles;
use crate::run_tests::CheckRun;
use compiler::hir_graph::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(particles)
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    let particles = Particles::of(&run.advance_to(150)?)?;
    // 161 measured: births and deaths follow the clock, not where the disks are.
    particles.verify_count_between(155, 167)?;
    particles.verify_all_inside(BOX_SIZE)?;
    // -0.34 measured, the spray's disks in the air included: on the floor, -0.9.
    particles.verify_mean_height_between(-0.42, -0.26)
}
