//! Particle Collision in a pool, shipped rules all (`res/Library`): a spray throwing disks up into
//! a box (Bounce in Bounds), each born at the spray's origin, falling back (Gravity) and piling up
//! at the bottom, each dying of age (Init Lifetime). The disks born together, at one point, part
//! each in a direction of its own rather than along one line; after the cut, the constraints run
//! over the pool's living particles in the grid's order, and the deaths come after them. Frame 30
//! shows the first disks landing. The second run draws the same images. The pile's steady state
//! is `collision_in_a_pool_steady`'s to check: past the first landings, the float precision of
//! each GPU sends every disk somewhere else.

use crate::Result;
use crate::graph_tests::particles::{
    BOX_SIZE, drawn, length, number, percentage, rule_instance, set_rule_inputs, vector,
};
use compiler::hir_graph::*;
use compiler::particles::{
    Dimension, HirParticleSystem, MinRateFrom, ParticleShape, ParticleSources,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use slots::Table;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(ParticleShape::Disk, particles)
}

/// The same scene again, in the same process: it draws the same images.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(ParticleShape::Disk, particles)
}

/// The system's particle Table, and its type.
pub(crate) fn particles(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let rules = vec![
        rule_instance(1, shipped!("Spray"))?,
        rule_instance(2, shipped!("Init Size"))?,
        rule_instance(3, shipped!("Init Lifetime"))?,
        rule_instance(4, shipped!("Gravity"))?,
        rule_instance(5, shipped!("Bounce in Bounds"))?,
        rule_instance(6, shipped!("Particle Collision"))?,
    ];
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            shape: ParticleShape::Disk,
            rules: rules.clone(),
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )?;
    set_rule_inputs(
        graph,
        &mut system,
        [
            (1, "rate", number(90.0)),
            (1, "speed", number(2.5)),
            (2, "size", length(0.04)),
            (4, "strength", number(3.0)),
            (5, "size", vector(BOX_SIZE.0, BOX_SIZE.1)),
            (5, "bounciness", percentage(0.0)),
        ],
    )?;
    plug_unwired_value_inputs_with_constants(graph, &mut system)?;
    let particle_table = system.output_table().clone();
    let particles = graph.add_node(system).output_pin_named("particles")?;
    Ok((particles, particle_table))
}
