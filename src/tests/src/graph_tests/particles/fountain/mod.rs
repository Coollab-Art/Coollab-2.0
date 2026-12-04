//! A fountain from the shipped rules (`res/Library`): Spray throwing particles up from
//! the bottom of the image, Gravity pulling them back down, Drag slowing them, each dying of age
//! once older than the lifetime Init Lifetime gave it. Frame 1 shows the first particles at the
//! spray's origin, frame 60 the fountain at its steady state: particles rising from the origin and
//! falling back on either side, none below the origin for long - which the death of age proves,
//! since without it they would fall out of the image and keep coming.

use crate::Result;
use compiler::SharedModuleResolver;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticleRuleInstance,
    ParticleSources, reflect_rule,
};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_rule_source;
use glam::DVec2;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use std::collections::HashSet;
use std::sync::Arc;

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
    fountain()
}

/// The same system again, in the same process: it draws the same image.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    fountain()
}

fn fountain() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let spray = rule(1, shipped!("Spray"))?;
    let gravity = rule(2, shipped!("Gravity"))?;
    let drag = rule(3, shipped!("Drag"))?;
    let lifetime = rule(5, shipped!("Init Lifetime"))?;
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
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// The shipped rule file `text`, placed by the UiNode `counter`.
fn rule(counter: u64, text: &str) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: UiNodePath::of_ui_node(NodeId::new(0, counter)),
        rule: Arc::new(reflect_rule(&read_rule_source(
            text,
            &SharedModuleResolver::none(),
        )?)?),
        undriven: HashSet::new(),
        filter: Default::default(),
    })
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
        let inputs = rule.rule.inputs(Dimension::Two).unwrap_or_default();
        for input in inputs.iter().filter(|input| !input.contract.compile_time) {
            let slot = &input.contract.id;
            let value = (values.iter())
                .find(|(counter, id, _)| {
                    UiNodePath::of_ui_node(NodeId::new(0, *counter)) == rule.id
                        && *id == slot.as_str()
                })
                .map(|(_, _, value)| value.clone())
                .or_else(|| input.default.clone())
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
