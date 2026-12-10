//! What the checked particle tests assert on the particle Table their graph read back: a
//! simulation's properties that hold whatever the trajectory each GPU's float precision sends a
//! particle on (`src/tests/README.md`, "Checked tests"). Each assertion errs with what it measured
//! and what it expected (`verify!`); each test gives its own bounds, saying why.

use crate::run_tests::Outputs;
use crate::{Result, verify};
use compiler::particles::ParticleShape;
use glam::DVec2;
use runtime::BufferData;
use slots::ElementRole;
use std::collections::HashMap;
use utils::{OptionExt, internal_error};

/// One particle of the Table.
#[derive(Clone, Copy, Debug)]
pub struct Particle {
    pub element_id: u64,
    pub position: DVec2,
    pub velocity: DVec2,
    pub size: DVec2,
}

/// The particles of a read-back particle Table: its `position`, `velocity`, `size` and
/// `element_id` columns.
#[derive(Debug)]
pub struct Particles(pub Vec<Particle>);

impl Particles {
    pub fn of(outputs: &Outputs) -> Result<Self> {
        let column = |role: ElementRole| rows_as_numbers(outputs.column(role.slot_id().as_str())?);
        let positions = column(ElementRole::Position)?;
        let velocities = column(ElementRole::Velocity)?;
        let sizes = column(ElementRole::Size)?;
        let ids = column(ElementRole::Id)?;
        let particles = (positions.into_iter().zip(velocities).zip(sizes).zip(ids))
            .map(|(((position, velocity), size), id)| {
                Ok(Particle {
                    element_id: id[0] as u64,
                    position: vector_of(&position)?,
                    velocity: vector_of(&velocity)?,
                    size: vector_of(&size)?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self(particles))
    }

    pub fn verify_count_between(&self, low: usize, high: usize) -> Result<()> {
        let count = self.0.len();
        verify!(
            (low..=high).contains(&count),
            "{count} particles, expected from {low} to {high}"
        );
        Ok(())
    }

    /// Every centre in the box of `size` centred on the origin, as Bounce in Bounds keeps them.
    pub fn verify_all_inside(&self, size: (f64, f64)) -> Result<()> {
        // A float's rounding at the walls.
        const TOLERANCE: f64 = 1e-4;
        let half = 0.5 * DVec2::new(size.0, size.1) + TOLERANCE;
        let outside = (self.0.iter()).find(|particle| particle.position.abs().cmpgt(half).any());
        verify!(
            outside.is_none(),
            "a particle is outside the box of {size:?}: {outside:?}"
        );
        Ok(())
    }

    /// No two particles overlapping by more than `fraction` of the smaller one's size: disks by
    /// their largest side, squares upright, as Particle Collision pushes them apart.
    pub fn verify_overlap_at_most(&self, shape: ParticleShape, fraction: f64) -> Result<()> {
        if let Some((overlap, a, b)) = self.worst_overlap(shape) {
            verify!(
                overlap <= fraction,
                "two particles overlap by {overlap:.3} of the smaller one's size, expected at most {fraction}: {a:?} and {b:?}"
            );
        }
        Ok(())
    }

    /// The deepest overlap of two particles, as a fraction of the smaller one's size, and them.
    fn worst_overlap(&self, shape: ParticleShape) -> Option<(f64, Particle, Particle)> {
        let mut worst: Option<(f64, Particle, Particle)> = None;
        for (index, a) in self.0.iter().enumerate() {
            for b in &self.0[index + 1..] {
                let (overlap, smaller) = match shape {
                    ParticleShape::Disk => (
                        0.5 * (a.size.max_element() + b.size.max_element())
                            - a.position.distance(b.position),
                        a.size.max_element().min(b.size.max_element()),
                    ),
                    ParticleShape::Square => (
                        (0.5 * (a.size + b.size) - (a.position - b.position).abs()).min_element(),
                        a.size.min_element().min(b.size.min_element()),
                    ),
                };
                let overlap = overlap / smaller;
                if worst.is_none_or(|(deepest, _, _)| overlap > deepest) {
                    worst = Some((overlap, *a, *b));
                }
            }
        }
        worst.filter(|(overlap, _, _)| *overlap > 0.0)
    }

    /// The centres' mean height between `low` and `high`: how high the pile stands. Not its
    /// highest particle's, which a GPU leaves perched on two others where another rolls it into
    /// the gap between them.
    pub fn verify_mean_height_between(&self, low: f64, high: f64) -> Result<()> {
        let mean = (self.0.iter())
            .map(|particle| particle.position.y)
            .sum::<f64>()
            / self.0.len() as f64;
        verify!(
            (low..=high).contains(&mean),
            "the particles' mean height is {mean:.3}, expected from {low} to {high}"
        );
        Ok(())
    }

    /// Each particle's `velocity` within `tolerance`, in units a second, of how far it moved since
    /// `before`, a frame of `frame_duration_in_seconds` earlier, over that frame: the Table's
    /// velocity is the particle's motion. A particle born since is not compared.
    pub fn verify_velocity_is_motion(
        &self,
        before: &Particles,
        frame_duration_in_seconds: f64,
        tolerance: f64,
    ) -> Result<()> {
        let worst = self.worst_against(before, |particle, was| {
            let motion = (particle.position - was.position) / frame_duration_in_seconds;
            particle.velocity.distance(motion)
        });
        if let Some((difference, particle, was)) = worst {
            verify!(
                difference <= tolerance,
                "a particle's velocity is {difference:.4} a second off its motion, expected at most {tolerance}: {particle:?}, the frame before {was:?}"
            );
        }
        Ok(())
    }

    /// No particle moved more than `distance` since `before`, the frame before: at rest. A
    /// particle born since is not compared.
    pub fn verify_moved_at_most(&self, before: &Particles, distance: f64) -> Result<()> {
        let farthest = self.worst_against(before, |particle, was| {
            particle.position.distance(was.position)
        });
        if let Some((moved, particle, was)) = farthest {
            verify!(
                moved <= distance,
                "a particle moved {moved:.5} in a frame, expected at most {distance}: {particle:?}, the frame before {was:?}"
            );
        }
        Ok(())
    }

    /// The particle `measure` gives the most for, against itself in `before`, and what it gave;
    /// `measure` takes a particle and the same particle in `before`. A particle born since is not
    /// measured.
    fn worst_against(
        &self,
        before: &Particles,
        measure: impl Fn(&Particle, &Particle) -> f64,
    ) -> Option<(f64, Particle, Particle)> {
        let before: HashMap<u64, &Particle> = (before.0.iter())
            .map(|particle| (particle.element_id, particle))
            .collect();
        (self.0.iter())
            .filter_map(|particle| {
                let was = before.get(&particle.element_id)?;
                Some((measure(particle, was), *particle, **was))
            })
            .max_by(|(a, ..), (b, ..)| a.total_cmp(b))
    }
}

/// Each element of `column`, as its numbers.
fn rows_as_numbers(column: &BufferData) -> Result<Vec<Vec<f64>>> {
    (0..column.known_len()?)
        .map(|row| {
            let value = column.element_value(row)?;
            value
                .numeric_components()
                .with_context(|| format!("a {} holds no numbers", value.variant_name()))
        })
        .collect()
}

/// A vector's two numbers, or a number's as both.
fn vector_of(components: &[f64]) -> Result<DVec2> {
    match components {
        [x, y] => Ok(DVec2::new(*x, *y)),
        [side] => Ok(DVec2::splat(*side)),
        _ => Err(internal_error!(
            "{} numbers make no 2D vector",
            components.len()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn particle(element_id: u64, x: f64, y: f64, side: f64) -> Particle {
        Particle {
            element_id,
            position: DVec2::new(x, y),
            velocity: DVec2::ZERO,
            size: DVec2::splat(side),
        }
    }

    #[test]
    fn disks_overlap_by_the_sum_of_their_radii_less_their_distance() {
        // Radii 0.1 and 0.05, 0.1 apart: 0.05 deep, half the smaller one's size.
        let particles = Particles(vec![particle(0, 0.0, 0.0, 0.2), particle(1, 0.1, 0.0, 0.1)]);
        assert!(
            particles
                .verify_overlap_at_most(ParticleShape::Disk, 0.51)
                .is_ok()
        );
        assert!(
            particles
                .verify_overlap_at_most(ParticleShape::Disk, 0.49)
                .is_err()
        );
    }

    #[test]
    fn squares_overlap_by_their_shallowest_axis() {
        // Deep along x, 0.02 along y: a square resting on another's corner.
        let particles = Particles(vec![
            particle(0, 0.0, 0.0, 0.1),
            particle(1, 0.01, 0.08, 0.1),
        ]);
        assert!(
            particles
                .verify_overlap_at_most(ParticleShape::Square, 0.21)
                .is_ok()
        );
        assert!(
            particles
                .verify_overlap_at_most(ParticleShape::Square, 0.19)
                .is_err()
        );
        // Apart along one axis: no overlap, however deep the other.
        let apart = Particles(vec![
            particle(0, 0.0, 0.0, 0.1),
            particle(1, 0.0, 0.11, 0.1),
        ]);
        assert!(
            apart
                .verify_overlap_at_most(ParticleShape::Square, 0.0)
                .is_ok()
        );
    }

    #[test]
    fn a_centre_past_a_wall_is_outside() {
        let inside = Particles(vec![particle(0, 1.2, -0.9, 0.1)]);
        assert!(inside.verify_all_inside((2.4, 1.8)).is_ok());
        let outside = Particles(vec![particle(0, 0.0, -0.91, 0.1)]);
        assert!(outside.verify_all_inside((2.4, 1.8)).is_err());
    }

    #[test]
    fn a_particle_is_followed_by_its_id_whatever_its_row() {
        let before = Particles(vec![particle(0, 0.0, 0.0, 0.1), particle(1, 1.0, 0.0, 0.1)]);
        let swapped = Particles(vec![particle(1, 1.0, 0.0, 0.1), particle(0, 0.0, 0.0, 0.1)]);
        assert!(swapped.verify_moved_at_most(&before, 0.0).is_ok());
        let moved = Particles(vec![
            particle(0, 0.0, 0.01, 0.1),
            particle(2, 5.0, 5.0, 0.1),
        ]);
        assert!(moved.verify_moved_at_most(&before, 0.005).is_err());
        // A particle born since moves from nowhere.
        assert!(moved.verify_moved_at_most(&before, 0.011).is_ok());
    }
}
