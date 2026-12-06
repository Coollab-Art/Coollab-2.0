//! Particle Collision in a pool, shipped rules all (`res/Library`): a spray throwing disks up into
//! a box (Bounce in Bounds), each born at the spray's origin, falling back (Gravity) and piling up
//! at the bottom, each dying of age (Init Lifetime). The disks born together, at one point, part
//! each in a direction of its own rather than along one line; after the cut, the constraints run
//! over the pool's living particles in the grid's order, and the deaths come after them. Frame 30
//! shows the first disks landing, frame 150 the pile in its steady state, the oldest disks gone.
//! The second run draws the same images.

use crate::Result;
use crate::graph_tests::particles::rule_instance;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::add_shape_drawing;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticleRuleInstance,
    ParticleShape, ParticleSources,
};
use compiler::plug_unwired_value_inputs_with_constants;
use glam::DVec2;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;

/// The text of the shipped rule file at `path`, in `res/Library`, without its
/// extension.
macro_rules! shipped {
    ($path:literal) => {
        include_str!(concat!(
            "../../../../../apps/editor/res/Library/Particles/",
            $path,
            ".clbbrick"
        ))
    };
}

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    collision_in_a_pool()
}

/// The same scene again, in the same process: it draws the same images.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    collision_in_a_pool()
}

fn collision_in_a_pool() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let rules = vec![
        rule_instance(1, shipped!("Spray"))?,
        rule_instance(2, shipped!("Init Size"))?,
        rule_instance(3, shipped!("Init Lifetime"))?,
        rule_instance(4, shipped!("Gravity"))?,
        rule_instance(5, shipped!("Bounce in Bounds"))?,
        rule_instance(6, shipped!("Particle Collision"))?,
    ];
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                shape: ParticleShape::Disk,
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
                (1, "rate", number(90.0)),
                (1, "speed", number(2.5)),
                (2, "size", number(0.04)),
                (4, "strength", number(3.0)),
                (5, "size", vector(2.4, 1.8)),
                (5, "bounciness", Value::Percentage(PercentageValue(0.0))),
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

fn ui_node_path(counter: u64) -> UiNodePath {
    UiNodePath::of_ui_node(NodeId::new(0, counter))
}

/// Each value input of each rule of `system` fed its value in `values`, by its rule and its
/// slot, else its default.
fn feed_inputs(
    graph: &mut HirGraph,
    system: &mut HirParticleSystem,
    rules: &[ParticleRuleInstance],
    values: &[(u64, &str, Value)],
) -> Result<()> {
    for rule in rules {
        let inputs = rule.reflected.inputs();
        for input in inputs.iter().filter(|input| !input.contract.compile_time) {
            let slot = &input.contract.id;
            let value = (values.iter())
                .find(|(counter, id, _)| ui_node_path(*counter) == rule.id && *id == slot.as_str())
                .map(|(_, _, value)| value.clone())
                .or_else(|| input.fields(Dimension::Two).default.clone())
                .expect("a rule's value input has a default");
            system
                .rule_input(&rule.id, slot)?
                .connect(graph.add_node(HirConstantDyn::new(value)))?;
        }
    }
    Ok(())
}

fn number(value: f64) -> Value {
    Value::Number(NumberValue(value))
}

fn vector(x: f64, y: f64) -> Value {
    Value::Vector2(Vector2Value(DVec2::new(x, y)))
}
