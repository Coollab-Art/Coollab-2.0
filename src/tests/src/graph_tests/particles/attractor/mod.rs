//! An attractor from the shipped rules (`res/Library`): particles born all over the
//! image (Spawn at Rate, Init Position in Box), each drifting off in a direction of its own (Init
//! Velocity at Random), pulled toward a point right of the centre (Attractor) and slowed (Drag), so
//! they settle around it rather than orbit it, turning from yellow to red and shrinking over the
//! lives Init Lifetime gives them (Color over Life, Size over Life from the size Init Size gives
//! them - copies of those rules from before they read a function of the age), dying at their end.
//! Frame 90 shows a cluster around the point, of the particles longest pulled, smaller and redder,
//! the yellow newborns still spread over the image - which only the attraction can gather: without
//! it, they would drift apart.

use crate::Result;
use crate::graph_tests::particles::rule_instance;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticleRuleInstance,
    ParticleSources,
};
use compiler::particles::{ParticleShape, add_shape_drawing};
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
    attractor()
}

/// The same system again, in the same process: it draws the same image.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    attractor()
}

fn attractor() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let spawn = rule_instance(1, shipped!("Spawn at Rate"))?;
    let position = rule_instance(2, shipped!("Init Position in Box"))?;
    let velocity = rule_instance(3, shipped!("Init Velocity at Random"))?;
    let attractor = rule_instance(4, shipped!("Attractor"))?;
    let lifetime = rule_instance(6, shipped!("Init Lifetime"))?;
    let size = rule_instance(7, shipped!("Init Size"))?;
    // Their shipped versions mix by their age two values fed here, as these copies of the shipped
    // ones before they took a function do: building a Keyframes is no graph test's.
    let color = rule_instance(8, include_str!("color_over_life.clbbrick"))?;
    let shrink = rule_instance(9, include_str!("size_over_life.clbbrick"))?;
    let drag = rule_instance(10, shipped!("Drag"))?;
    let rules = vec![
        spawn, position, velocity, attractor, lifetime, size, color, shrink, drag,
    ];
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
                (2, "size", vector(2.6, 2.0)),
                (3, "speed", number(0.2)),
                (4, "center", vector(0.4, 0.0)),
                (4, "strength", number(1.5)),
                (6, "lifetime", number(2.5)),
                (7, "size", number(0.06)),
                (9, "start", number(1.0)),
                (9, "end", number(0.5)),
                (10, "amount", number(1.0)),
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
                .find(|(counter, id, _)| {
                    UiNodePath::of_ui_node(NodeId::new(0, *counter)) == rule.id
                        && *id == slot.as_str()
                })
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
