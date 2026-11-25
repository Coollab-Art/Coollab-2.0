//! A pool's deaths Table: the particles that died over a frame's steps, every step's deaths once.
//! A spawner gives birth to three particles a step (`rules/three_a_step.clbparticlerule`), each
//! killed once older than 0.011 seconds (`rules/kill_old.clbparticlerule`), stepped at 240 Hz:
//! four substeps a frame of 1/60 s, frame 0 one step of no duration. A particle ages a step's
//! duration in each update, its birth's step's included, so one born in a step of 1/240 s dies two
//! steps later. Frame 0 kills none, its three newborns, `element_id`s 0 to 2, not aged; frame 1's
//! four steps kill 0 to 8, those born at frame 0 and at its own first two steps; frame 2's, 9 to
//! 20 - twelve a frame once it runs, none twice, none lost, which a Table holding the frame's last
//! step's deaths alone, or every step's since the start, would not give. Read back, and sorted by
//! `element_id`, since the GPU appends them in no fixed order.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSystem, MinRateFrom, ParticleRuleInstance, ParticleSources, reflect_rule,
};
use compiler::table::DtnSortRows;
use coollab_formats::read_particle_rule;
use runtime::operations::prelude::DataType;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{SlotId, Table};
use std::collections::HashSet;
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let spawner = rule(1, include_str!("../rules/three_a_step.clbparticlerule"))?;
    let kill = rule(2, include_str!("../rules/kill_old.clbparticlerule"))?;
    let mut system = DtnParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![spawner, kill],
            ..ParticleSources::default()
        },
        MinRateFrom::Input,
    )?;
    system
        .min_rate_input()?
        .connect(graph.add_node(DtnConstant::new(FrequencyValue(240.0))));
    system
        .rule_input(
            &UiNodePath::of_ui_node(NodeId::new(0, 2)),
            &SlotId::new("lifetime")?,
        )?
        .connect(graph.add_node(DtnConstant::new(NumberValue(0.011))))?;
    let deaths_table = (system.readable_outputs().iter())
        .find(|output| output.contract.id.as_str() == "deaths")
        .and_then(|output| output.contract.slot_type().as_table())
        .expect("a pool outputs its deaths Table");
    let deaths = graph.add_node(system).output_pin_named("deaths")?;
    let table_type = deaths.data_type();
    let read_back = {
        let mut read_back = DtnReadBack::new(table_type.clone())?;
        read_back.data.connect(deaths)?;
        graph.add_node(read_back)
    };
    let sorted = {
        let mut sorted = DtnMatchOption::new(
            table_type.clone(),
            table_type.clone(),
            Box::new(sorted_by_id(&deaths_table, table_type)?),
            Box::new(empty(&deaths_table)?),
        );
        sorted.option.connect(read_back)?;
        graph.add_node(sorted)
    };
    graph.set_output(sorted);
    Ok(Box::new(graph))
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

/// The Table it is called with, sorted by `element_id`.
fn sorted_by_id(table: &Table, table_type: DataType) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let read_back = graph.add_parameter_dyn("table", table_type);
    let sorted = {
        let mut sorted = DtnSortRows::new(table.clone());
        sorted.table.connect(read_back)?;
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

/// A `table` of no row.
fn empty(table: &Table) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let mut parse = DtnParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(b"element_id,age".to_vec()))));
    let empty = graph.add_node(parse);
    graph.set_output(empty);
    Ok(graph)
}
