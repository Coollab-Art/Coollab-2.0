//! A pool's `finished` event, read as whether it fired that frame. A spray throws three
//! particles a step and is told to stop from frame 1 on, while it still asks for its three
//! (`rules/stubborn_spray.clbbrick`): its end is sticky, so frame 1 still gives birth, and
//! no step after it does. Each particle dies once older than 0.11 seconds: those of frames 0 and
//! 1 are both 7/60 seconds old at frame 7, whose update kills the last of them. Frame 8's step
//! counts no particle, no birth and every spawner ended, which its counters read back say: its
//! event fires then, and on no other frame.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSystem, MinRateFrom, ParticleRuleInstance, ParticleSources, reflect_rule,
};
use coollab_formats::read_rule_source;
use coollab_formats::shipped_modules;
use glam::DVec2;
use runtime::operations::prelude::Comparison;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{ClockRole, InheritedRole, SlotId};
use std::collections::HashSet;
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    stopping_spray(None, Death::KillRule)
}

/// What kills `stopping_spray`'s particles.
pub(super) enum Death {
    /// `kill_old`, at 0.11 seconds.
    KillRule,
    /// Their age reaching the default lifetime alone.
    OfAge,
    /// None: the shipped Never Die makes them live forever.
    Never,
}

/// The spray told to stop from frame 1 on, its particles dying as `death` says, its rules stepped
/// at `min_rate`: its `finished` event.
pub(super) fn stopping_spray(
    min_rate: Option<FrequencyValue>,
    death: Death,
) -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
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
    let mut spray = rule(1, include_str!("../rules/stubborn_spray.clbbrick"))?;
    Arc::make_mut(&mut spray.rule).min_rate = min_rate;
    let mut rules = vec![spray];
    match death {
        Death::KillRule => rules.push(rule(3, include_str!("../rules/kill_old.clbbrick"))?),
        Death::OfAge => {}
        Death::Never => rules.push(rule(
            3,
            include_str!("../../../../../apps/editor/res/Library/Particles/Never Die.clbbrick"),
        )?),
    }
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules,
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
    if let Death::KillRule = death {
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 3)),
                &SlotId::new("lifetime")?,
            )?
            .connect(graph.add_node(HirConstant::new(NumberValue(0.11))))?;
    }
    let finished = graph.add_node(system).output_pin_named("finished")?;
    graph.set_output(finished);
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
