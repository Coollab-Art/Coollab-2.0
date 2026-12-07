//! A burst larger than the free slots: a spray throwing twenty particles on frame 0 alone, into a
//! pool of four slots. The four slots take the first four births; the sixteen others wait, never
//! dropped, and the pool, finding births waiting in its counters read back, grows before the next
//! step gives birth to them, though the spray then throws nothing more. Its `element_id` and
//! `age` columns are read back (`read_back_sorted`) and sorted by `element_id` - the GPU appends
//! the slots of its living particles in no fixed order - written as a CSV: frame 0 holds the
//! particles 0 to 3, frame 2 all twenty, each two steps old, the sixteen born a step late aged
//! as much, since a particle is updated in the step it is born.

use super::{columns_of, read_back_sorted};
use crate::Result;
use crate::graph_tests::particles::{number, rule_instance, set_rule_inputs, ui_node_path, vector};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{Dimension, HirParticleSystem, MinRateFrom, ParticleSources};
use runtime::operations::prelude::Comparison;
use slots::prelude::*;
use slots::{ClockRole, ElementRole, InheritedRole, SlotId, Table};
use std::num::NonZeroU32;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    burst()
}

/// The same pool again, in the same process: what the first run left in the cache store changes
/// nothing of its Table.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    burst()
}

fn burst() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let first_frame = {
        let mut first_frame = HirCompareNumbers::new(Comparison::Less);
        first_frame
            .x
            .connect(graph.role_parameter(&InheritedRole::Clock(ClockRole::FrameIndex)))?;
        first_frame
            .y
            .connect(graph.add_node(HirConstant::new(NumberValue(0.5))));
        graph.add_node(first_frame)
    };
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![rule_instance(1, include_str!("../rules/spray.clbbrick"))?],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.initial_capacity = NonZeroU32::new(4).expect("4 is not 0");
        set_rule_inputs(
            &mut graph,
            &mut system,
            [
                (1, "count", Value::Integer(IntegerValue(20))),
                (1, "origin", vector(0.0, -0.8)),
                (1, "speed", number(1.0)),
                (1, "spread", number(0.8)),
                (1, "size", number(0.06)),
            ],
        )?;
        system
            .rule_input(&ui_node_path(1), &SlotId::new("spraying")?)?
            .connect(first_frame)?;
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    // The columns every GPU computes alike: an id, and a sum of steps.
    let columns: Vec<_> = [ElementRole::Id, ElementRole::Age]
        .into_iter()
        .map(|role| particle_table.column_with_role(role).cloned())
        .collect::<Option<_>>()
        .expect("the pool stores an id and an age");
    let identified = Table::new(columns, Vec::new())?;
    let ids_and_ages = columns_of(&mut graph, &particles, &particle_table, &identified)?;
    let sorted = read_back_sorted(&mut graph, ids_and_ages, &identified, "element_id")?;
    graph.set_output(sorted);
    Ok(Box::new(graph))
}
