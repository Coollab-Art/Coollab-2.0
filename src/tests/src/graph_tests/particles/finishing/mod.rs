//! A pool's `finished` event, read as whether it fired that frame. A spray throws three
//! particles a step and is told to stop from frame 1 on, while it still asks for its three
//! (`rules/stubborn_spray.clbparticlerule`): its end is sticky, so frame 1 still gives birth, and
//! no step after it does. Each particle dies once older than 0.11 seconds: those of frames 0 and
//! 1 are both 7/60 seconds old at frame 7, whose update kills the last of them. Frame 8's step
//! counts no particle, no birth and every spawner ended, which its counters read back say: its
//! event fires then, and on no other frame.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSystem, MinRateFrom, ParticleRuleInstance, reflect_rule,
};
use coollab_formats::read_particle_rule;
use glam::DVec2;
use runtime::NodeId;
use runtime::operations::prelude::Comparison;
use slots::prelude::*;
use slots::{ClockRole, InheritedRole, SlotId};
use std::collections::HashSet;
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    stopping_spray(None)
}

/// The spray told to stop from frame 1 on, its particles living 0.11 seconds, its rules stepped
/// at `min_rate`: its `finished` event.
pub(super) fn stopping_spray(min_rate: Option<FrequencyValue>) -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let stopped = {
        let mut after_frame_0 = DtnCompareNumbers::new(Comparison::Less);
        after_frame_0
            .x
            .connect(graph.add_node(DtnConstant::new(NumberValue(0.5))));
        after_frame_0
            .y
            .connect(graph.role_parameter(&InheritedRole::Clock(ClockRole::FrameIndex)))?;
        graph.add_node(after_frame_0)
    };
    let mut kill_old = rule(3, include_str!("../rules/kill_old.clbparticlerule"))?;
    Arc::make_mut(&mut kill_old.rule).min_rate = min_rate;
    let mut system = DtnParticleSystem::new(
        Dimension::Two,
        vec![
            rule(1, include_str!("../rules/stubborn_spray.clbparticlerule"))?,
            rule(2, include_str!("../rules/age.clbparticlerule"))?,
            kill_old,
        ],
        None,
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
        (1, "size", Value::Number(NumberValue(0.03))),
        (3, "lifetime", Value::Number(NumberValue(0.11))),
    ] {
        system
            .rule_input(NodeId::new(0, rule), &SlotId::new(slot)?)?
            .connect(graph.add_node(DtnConstantDyn::new(value)))?;
    }
    system
        .rule_input(NodeId::new(0, 1), &SlotId::new("stopped")?)?
        .connect(stopped)?;
    let finished = graph.add_node(system).output_pin_named("finished")?;
    graph.set_output(finished);
    Ok(Box::new(graph))
}

/// The rule file `text`, placed by the UiNode `counter`.
fn rule(counter: u64, text: &str) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: NodeId::new(0, counter),
        rule: Arc::new(reflect_rule(&read_particle_rule(text)?.source)?),
        undriven: HashSet::new(),
    })
}
