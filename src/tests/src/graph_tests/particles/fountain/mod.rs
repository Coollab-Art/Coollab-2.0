//! A fountain from the shipped rules (`res/Library`): Spray throwing particles up from
//! the bottom of the image, Gravity pulling them back down, Drag slowing them, each dying of age
//! once older than the lifetime Init Lifetime gave it. Frame 1 shows the first particles at the
//! spray's origin, frame 60 the fountain at its steady state: particles rising from the origin and
//! falling back on either side, none below the origin for long - which the death of age proves,
//! since without it they would fall out of the image and keep coming.

use crate::Result;
use crate::graph_tests::add_shape_drawing;
use crate::graph_tests::particles::{feed_inputs, number, rule_instance, vector};
use compiler::hir_graph::*;
use compiler::particles::ParticleShape;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticleSources,
};
use compiler::plug_unwired_value_inputs_with_constants;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    fountain()
}

/// The same system again, in the same process: it draws the same image.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    fountain()
}

fn fountain() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let spray = rule_instance(1, shipped!("Spray"))?;
    let gravity = rule_instance(2, shipped!("Gravity"))?;
    let drag = rule_instance(3, shipped!("Drag"))?;
    let lifetime = rule_instance(5, shipped!("Init Lifetime"))?;
    let rules = vec![spray, gravity, drag, lifetime];
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: rules.clone(),
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        feed_inputs(
            &mut graph,
            &mut system,
            &rules,
            &[
                (1, "rate", number(150.0)),
                (1, "origin", vector(0.0, -0.9)),
                (1, "spread", number(0.5)),
                (1, "speed", number(2.6)),
                (2, "strength", number(3.0)),
                (3, "amount", number(0.4)),
                (5, "lifetime", number(1.6)),
            ],
        )?;
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    let sprites = {
        let mut sprites = HirParticleSprites::new(particle_table)?;
        sprites.particles.connect(particles)?;
        sprites
            .sprite
            .connect(add_shape_drawing(&mut graph, ParticleShape::Disk)?)?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}
