//! The shipped Spawn Burst on Event (`res/Library`), fired by another system's
//! `finished` event - an event that exists, unlike a time loop's jump, which no driver sets yet. The
//! other system is `finishing`'s, unseen: a spray told to stop from frame 1 on, whose last
//! particle dies on frame 7, so it finishes on frame 8. The burst's system, stepped at 240 Hz -
//! four substeps a frame - gives birth to its 24 particles in frame 8's first substep alone, each
//! thrown in a random direction by Init Velocity at Random: frame 7 is empty, frame 8 the 24
//! particles barely apart, frame 20 a ring of them, never four times as many, which a burst in
//! every substep would give.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticleRuleInstance,
    ParticleSources, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_rule_source;
use coollab_formats::shipped_modules;
use glam::DVec2;
use runtime::operations::prelude::Comparison;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{ClockRole, InheritedRole, SlotId};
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
    burst()
}

/// The same systems again, in the same process: they draw the same image.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    burst()
}

fn burst() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let finished = stopping_spray_finished(&mut graph)?;
    let burst = rule(3, shipped!("Spawn Burst on Event"))?;
    let velocity = rule(4, shipped!("Init Velocity at Random"))?;
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![burst, velocity],
                ..ParticleSources::default()
            },
            MinRateFrom::Input,
        )?;
        system
            .min_rate_input()?
            .connect(graph.add_node(HirConstant::new(FrequencyValue(240.0))));
        for (rule, slot, value) in [
            (3, "count", Value::Integer(IntegerValue(24))),
            (
                3,
                "position",
                Value::Vector2(Vector2Value(DVec2::new(0.0, 0.1))),
            ),
            (4, "speed", Value::Number(NumberValue(2.0))),
            (
                4,
                "speed_variation",
                Value::Normalized(NormalizedValue(0.0)),
            ),
        ] {
            system
                .rule_input(
                    &UiNodePath::of_ui_node(NodeId::new(0, rule)),
                    &SlotId::new(slot)?,
                )?
                .connect(graph.add_node(HirConstantDyn::new(value)))?;
        }
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 3)),
                &SlotId::new("burst")?,
            )?
            .connect(finished)?;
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

/// The `finished` event of a spray throwing three particles a step, told to stop from frame 1 on,
/// each particle killed once older than 0.11 seconds: it fires on frame 8.
fn stopping_spray_finished(graph: &mut HirGraph) -> Result<OutputPin<TypedAtConstruction>> {
    let stopped = {
        let mut after_frame_0 = HirCompareNumbers::new(Comparison::Less);
        after_frame_0
            .x
            .connect(graph.add_node(HirConstant::new(NumberValue(0.5))));
        after_frame_0
            .y
            .connect(graph.role_parameter(&InheritedRole::Clock(ClockRole::FrameIndex)))?;
        graph.add_node(after_frame_0)
    };
    let spray = rule(1, include_str!("../rules/stubborn_spray.clbbrick"))?;
    let kill = rule(2, include_str!("../rules/kill_old.clbbrick"))?;
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![spray, kill],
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
        (1, "speed", Value::Number(NumberValue(1.0))),
        (1, "spread", Value::Number(NumberValue(0.8))),
        (1, "size", Value::Number(NumberValue(0.06))),
        (2, "lifetime", Value::Number(NumberValue(0.11))),
    ] {
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, rule)),
                &SlotId::new(slot)?,
            )?
            .connect(graph.add_node(HirConstantDyn::new(value)))?;
    }
    system
        .rule_input(
            &UiNodePath::of_ui_node(NodeId::new(0, 1)),
            &SlotId::new("stopped")?,
        )?
        .connect(stopped)?;
    graph.add_node(system).output_pin_named("finished")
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
