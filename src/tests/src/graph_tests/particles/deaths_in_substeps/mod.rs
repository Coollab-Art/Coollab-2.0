//! A pool's deaths Table: the particles that died over a frame's steps, every step's deaths once.
//! A spawner gives birth to three particles a step (`rules/three_a_step.clbbrick`), each
//! killed once older than 0.011 seconds (`rules/kill_old.clbbrick`), stepped at 240 Hz:
//! four substeps a frame of 1/60 s, frame 0 one step of no duration. A particle ages a step's
//! duration in each update, its birth's step's included, so one born in a step of 1/240 s dies two
//! steps later. Frame 0 kills none, its three newborns, `element_id`s 0 to 2, not aged; frame 1's
//! four steps kill 0 to 8, those born at frame 0 and at its own first two steps; frame 2's, 9 to
//! 20 - twelve a frame once it runs, none twice, none lost, which a Table holding the frame's last
//! step's deaths alone, or every step's since the start, would not give. Read back, and sorted by
//! `element_id`, since the GPU appends them in no fixed order.

use super::read_back;
use crate::Result;
use crate::graph_tests::particles::{rule_instance, ui_node_path};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{Dimension, HirParticleSystem, MinRateFrom, ParticleSources};
use slots::SlotId;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let spawner = rule_instance(1, include_str!("../rules/three_a_step.clbbrick"))?;
    let kill = rule_instance(2, include_str!("../rules/kill_old.clbbrick"))?;
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![spawner, kill],
            ..ParticleSources::default()
        },
        MinRateFrom::Input,
    )?;
    system
        .min_rate_input()?
        .connect(graph.add_node(HirConstant::new(FrequencyValue(240.0))));
    system
        .rule_input(&ui_node_path(2), &SlotId::new("lifetime")?)?
        .connect(graph.add_node(HirConstant::new(NumberValue(0.011))))?;
    let deaths_table = (system.readable_outputs().iter())
        .find(|output| output.contract.id.as_str() == "deaths")
        .and_then(|output| output.contract.slot_type().as_table())
        .expect("a pool outputs its deaths Table");
    let deaths = graph.add_node(system).output_pin_named("deaths")?;
    let sorted = read_back(&mut graph, deaths, &deaths_table)?;
    graph.set_output(sorted);
    Ok(Box::new(graph))
}
