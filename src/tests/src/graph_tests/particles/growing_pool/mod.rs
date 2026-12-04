//! A pool growing from eight slots renders what one starting with plenty renders: a spray
//! throwing six particles a step, each living 1.2 seconds, needs about 430 slots, so the small
//! pool doubles past half full - 16, 32, ... 1024 - each time its buffers copied into bigger
//! ones and the new slots pushed onto its dead stack, with no particle lost, moved or born late
//! on the way: past half full, it grows before the next step's births could miss a slot.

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
use std::num::NonZeroU32;
use std::sync::Arc;

pub fn test_from_eight_slots() -> Result<Box<dyn ErasedHirNode>> {
    spray(8)
}

pub fn test_from_plenty() -> Result<Box<dyn ErasedHirNode>> {
    spray(4096)
}

/// The spray, drawn, in a pool starting with `initial_capacity` slots.
fn spray(initial_capacity: u32) -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![
                    rule(1, include_str!("../rules/spray.clbbrick"))?,
                    rule(2, include_str!("../rules/gravity.clbbrick"))?,
                    rule(4, include_str!("../rules/kill_old.clbbrick"))?,
                ],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.initial_capacity = NonZeroU32::new(initial_capacity).expect("a pool holds a slot");
        for (rule, slot, value) in [
            (1, "count", Value::Integer(IntegerValue(6))),
            (
                1,
                "origin",
                Value::Vector2(Vector2Value(DVec2::new(0.0, -0.8))),
            ),
            (1, "speed", Value::Number(NumberValue(2.0))),
            (1, "spread", Value::Number(NumberValue(1.2))),
            (1, "size", Value::Number(NumberValue(0.06))),
            (1, "spraying", Value::Bool(BoolValue(true))),
            (2, "strength", Value::Number(NumberValue(3.0))),
            (
                2,
                "direction",
                Value::Direction2D(Direction2DValue(DVec2::new(0.0, -1.0))),
            ),
            (4, "lifetime", Value::Number(NumberValue(1.2))),
        ] {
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
