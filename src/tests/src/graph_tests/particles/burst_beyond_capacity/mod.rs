//! A burst larger than the free slots: a spray throwing twenty particles on frame 0 alone, into a
//! pool of four slots. The four slots take the first four births; the sixteen others wait, never
//! dropped, and the pool, finding births waiting in its counters read back, grows before the next
//! step gives birth to them, though the spray then throws nothing more. The pool's Table is read
//! back (`DtnReadBack`, awaited, so never nothing read back yet) and sorted by `element_id` - the
//! GPU appends the slots of its living particles in no fixed order - its `element_id` and `age`
//! columns written as a CSV: frame 0 holds
//! the particles 0 to 3, frame 2 all twenty, each two steps old, the sixteen born a step late aged
//! as much, since a particle is updated in the step it is born.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSystem, MinRateFrom, ParticleRuleInstance, ParticleSources, reflect_rule,
};
use compiler::pin::InputPinGroup;
use compiler::table::DtnSortRows;
use coollab_formats::read_particle_rule;
use glam::DVec2;
use runtime::operations::prelude::{Comparison, DataType};
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{ClockRole, ElementRole, InheritedRole, SlotId, Table};
use std::collections::HashSet;
use std::num::NonZeroU32;
use std::sync::Arc;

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
            ParticleSources {
                rules: vec![rule(1, include_str!("../rules/spray.clbparticlerule"))?],
                ..ParticleSources::default()
            },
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
                .rule_input(
                    &UiNodePath::of_ui_node(NodeId::new(0, 1)),
                    &SlotId::new(slot)?,
                )?
                .connect(graph.add_node(DtnConstantDyn::new(value)))?;
        }
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 1)),
                &SlotId::new("spraying")?,
            )?
            .connect(first_frame)?;
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    let particles_type = particles.data_type();
    let read_back = {
        let mut read_back = DtnReadBack::new(particles_type.clone())?;
        read_back.data.connect(particles)?;
        graph.add_node(read_back)
    };
    // The columns every GPU computes alike: an id, and a sum of steps.
    let columns: Vec<_> = [ElementRole::Id, ElementRole::Age]
        .into_iter()
        .map(|role| particle_table.column_with_role(role).cloned())
        .collect::<Option<_>>()
        .expect("the pool stores an id and an age");
    let sorted = {
        let identified = Table::new(columns, Vec::new())?;
        let mut sorted = DtnMatchOption::new(
            particles_type.clone(),
            DataType::Slot(identified.slot_type()),
            Box::new(sorted_ids_and_ages(
                &particle_table,
                particles_type,
                &identified,
            )?),
            Box::new(empty(identified)?),
        );
        sorted.option.connect(read_back)?;
        graph.add_node(sorted)
    };
    graph.set_output(sorted);
    Ok(Box::new(graph))
}

/// The `identified` columns of the particle Table it is called with, sorted by `element_id`.
fn sorted_ids_and_ages(
    particle_table: &Table,
    particles_type: DataType,
    identified: &Table,
) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let particles = graph.add_parameter_dyn("particles", particles_type);
    let ids_and_ages = {
        let mut table = DtnBundle::new(slots::Bundle::clone(identified));
        for column in identified.columns() {
            let mut member =
                DtnBundleMember::new(slots::Bundle::clone(particle_table), &column.id)?;
            member.bundle.connect(particles.clone())?;
            table
                .input_pin(column.id.as_str())?
                .connect(graph.add_node(member))?;
        }
        graph.add_node(table)
    };
    let sorted = {
        let mut sorted = DtnSortRows::new(identified.clone());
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
    Ok(graph)
}

/// `table` with no row: a CSV of its header alone.
fn empty(table: Table) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let header: Vec<&str> = (table.columns()).map(|column| column.id.as_str()).collect();
    let bytes = Arc::new(header.join(",").into_bytes());
    let mut parse = DtnParseCsv::new(table)?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(bytes)));
    let empty = graph.add_node(parse);
    graph.set_output(empty);
    Ok(graph)
}

/// The rule file `text`, placed by the UiNode `counter`.
fn rule(counter: u64, text: &str) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: UiNodePath::of_ui_node(NodeId::new(0, counter)),
        rule: Arc::new(reflect_rule(&read_particle_rule(text)?.source)?),
        undriven: HashSet::new(),
        filter: Default::default(),
    })
}
