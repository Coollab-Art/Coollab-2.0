//! A burst larger than the free slots: a spray throwing twenty particles on frame 0 alone, into a
//! pool of four slots. The four slots take the first four births; the sixteen others wait, never
//! dropped, and the pool, finding births waiting in its counters read back, grows before the next
//! step gives birth to them, though the spray then throws nothing more. The pool's Table is read
//! back (`DtnReadBack`) and sorted by `element_id` - the GPU appends the slots of its living
//! particles in no fixed order - its `element_id` and `age` columns written as a CSV: frame 0 holds
//! the particles 0 to 3, frame 2 all twenty, each two steps old, the sixteen born a step late aged
//! as much, since a particle is updated in the step it is born.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSystem, MinRateFrom, ParticleRuleInstance, reflect_rule,
};
use compiler::table::DtnSortRows;
use coollab_formats::read_particle_rule;
use glam::DVec2;
use runtime::NodeId;
use runtime::operations::prelude::Comparison;
use slots::prelude::*;
use slots::{ClockRole, ElementRole, InheritedRole, SlotId, Table};
use std::collections::HashSet;
use std::num::NonZeroU32;

pub fn test_first_run() -> Result<Box<dyn ErasedDataNode>> {
    burst()
}

/// The same pool again, in the same process: what the first run left in the cache store changes
/// nothing of its Table.
pub fn test_second_run() -> Result<Box<dyn ErasedDataNode>> {
    burst()
}

fn burst() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let first_frame = {
        let mut first_frame = DtnCompareNumbers::new(Comparison::Less);
        first_frame
            .x
            .connect(graph.role_parameter(&InheritedRole::Clock(ClockRole::FrameIndex)))?;
        first_frame
            .y
            .connect(graph.add_node(DtnConstant::new(NumberValue(0.5))));
        graph.add_node(first_frame)
    };
    let particles = {
        let mut system = DtnParticleSystem::new(
            Dimension::Two,
            vec![
                rule(1, include_str!("../rules/spray.clbparticlerule"))?,
                rule(2, include_str!("../rules/age.clbparticlerule"))?,
            ],
            None,
            MinRateFrom::Rules,
        )?;
        system.initial_capacity = NonZeroU32::new(4).expect("4 is not 0");
        for (slot, value) in [
            ("count", Value::Integer(IntegerValue(20))),
            (
                "origin",
                Value::Vector2(Vector2Value(DVec2::new(0.0, -0.8))),
            ),
            ("speed", Value::Number(NumberValue(1.0))),
            ("spread", Value::Number(NumberValue(0.8))),
            ("size", Value::Number(NumberValue(0.03))),
        ] {
            system
                .rule_input(NodeId::new(0, 1), &SlotId::new(slot)?)?
                .connect(graph.add_node(DtnConstantDyn::new(value)))?;
        }
        system
            .rule_input(NodeId::new(0, 1), &SlotId::new("spraying")?)?
            .connect(first_frame)?;
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    let read_back = {
        let mut read_back = DtnReadBack::new(particles.data_type())?;
        read_back.data.connect(particles)?;
        graph.add_node(read_back)
    };
    // The columns every GPU computes alike: an id, and a sum of steps.
    let columns: Vec<_> = [ElementRole::Id, ElementRole::Age]
        .into_iter()
        .map(|role| particle_table.column_with_role(role).cloned())
        .collect::<Option<_>>()
        .expect("the pool stores an id and an age");
    let identified = Table::new(columns.clone(), Vec::new())?;
    let ids_and_ages = {
        let mut table = DtnBundle::new(slots::Bundle::clone(&identified));
        for column in &columns {
            let mut member =
                DtnBundleMember::new(slots::Bundle::clone(&particle_table), &column.id)?;
            member.bundle.connect(read_back.clone())?;
            table
                .input_pin(column.id.as_str())?
                .connect(graph.add_node(member))?;
        }
        graph.add_node(table)
    };
    let sorted = {
        let mut sorted = DtnSortRows::new(identified);
        sorted.table.connect(ids_and_ages)?;
        sorted
            .key
            .connect(graph.add_node(DtnConstant::new(TextValue("element_id".to_owned()))));
        sorted
            .descending
            .connect(graph.add_node(DtnConstant::new(BoolValue(false))));
        graph.add_node(sorted)
    };
    graph.set_output(sorted);
    Ok(Box::new(graph))
}

/// The rule file `text`, placed by the UiNode `counter`.
fn rule(counter: u64, text: &str) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: NodeId::new(0, counter),
        rule: reflect_rule(&read_particle_rule(text)?.source)?,
        undriven: HashSet::new(),
    })
}
