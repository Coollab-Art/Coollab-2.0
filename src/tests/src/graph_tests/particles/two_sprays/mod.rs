//! Two spawners giving birth into one pool: a spray of big particles on the left throwing two a
//! step, one of small particles on the right throwing four, both under one gravity, killed by one
//! lifetime, drawn by one renderer. Each spawner's particles take their slots from the same dead
//! stack and their `element_id`s from the same counter, the emit kernel serving the left one
//! first: the two fountains show, side by side, each as dense as its count.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticleRuleInstance,
    ParticleSources, reflect_rule,
};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_rule_source;
use coollab_formats::shipped_modules;
use glam::DVec2;
use runtime::{NodeId, UiNodePath};
use slots::SlotId;
use slots::prelude::*;
use std::collections::HashSet;
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let spray = include_str!("../rules/spray.clbbrick");
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![
                    rule(1, spray)?,
                    rule(2, spray)?,
                    rule(3, include_str!("../rules/gravity.clbbrick"))?,
                    rule(5, include_str!("../rules/kill_old.clbbrick"))?,
                ],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        let mut inputs = Vec::new();
        for (sprayer, count, x, size) in [(1, 2, -0.6, 0.14), (2, 4, 0.6, 0.06)] {
            inputs.extend([
                (sprayer, "count", Value::Integer(IntegerValue(count))),
                (
                    sprayer,
                    "origin",
                    Value::Vector2(Vector2Value(DVec2::new(x, -0.8))),
                ),
                (sprayer, "speed", Value::Number(NumberValue(2.0))),
                (sprayer, "spread", Value::Number(NumberValue(0.8))),
                (sprayer, "size", Value::Number(NumberValue(size))),
                (sprayer, "spraying", Value::Bool(BoolValue(true))),
            ]);
        }
        inputs.push((3, "strength", Value::Number(NumberValue(3.0))));
        inputs.push((
            3,
            "direction",
            Value::Direction2D(Direction2DValue(DVec2::new(0.0, -1.0))),
        ));
        inputs.push((5, "lifetime", Value::Number(NumberValue(1.2))));
        for (rule, slot, value) in inputs {
            system
                .rule_input(
                    &UiNodePath::of_ui_node(NodeId::new(0, rule)),
                    &SlotId::new(slot)?,
                )?
                .connect(graph.add_node(HirConstantDyn::new(value)))?;
        }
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

/// The rule file `text`, placed by the UiNode `counter`.
fn rule(counter: u64, text: &str) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: UiNodePath::of_ui_node(NodeId::new(0, counter)),
        rule: Arc::new(reflect_rule(
            &read_rule_source(text, &shipped_modules())?,
            Dimension::Two,
        )?),
        undriven: HashSet::new(),
        filter: Default::default(),
    })
}
