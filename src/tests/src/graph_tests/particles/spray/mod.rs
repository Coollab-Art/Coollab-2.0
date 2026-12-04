//! A pool of particles: a spray throwing three particles up from the bottom of the image each
//! step, each in a direction of its own (`rules/spray.clbbrick`), pulled down by gravity,
//! killed once older than 1.2 seconds (`kill_old`), drawn as sprites. Frame 0 shows the
//! first three at the spray's origin - its one step lasts no time - frame 1 a step later, those
//! three barely moved and three more at the origin, and frame 60 a fountain at its steady state:
//! the particles born over the last 1.2 seconds, the oldest falling back, none older.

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

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    spray()
}

/// The same pool again, in the same process: what the first run left in the cache store changes
/// nothing of its image.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    spray()
}

fn spray() -> Result<Box<dyn ErasedHirNode>> {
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
        for (rule, slot, value) in [
            (1, "count", Value::Integer(IntegerValue(3))),
            (
                1,
                "origin",
                Value::Vector2(Vector2Value(DVec2::new(0.0, -0.8))),
            ),
            (1, "speed", Value::Number(NumberValue(2.0))),
            (1, "spread", Value::Number(NumberValue(0.8))),
            (1, "size", Value::Number(NumberValue(0.08))),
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
