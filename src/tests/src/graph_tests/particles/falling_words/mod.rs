//! A particle system over a Table of words: each row a particle, at its `position` (the CSV's
//! `position_x` and `position_y` columns) with its `size`, pulled down by gravity and slowed
//! by drag, drawn as sprites. Frame 0 shows the words where the Table puts them - its one step
//! lasts no time - frame 1 one step later, barely moved from there, and frame 30 every word half a second
//! into its fall, all at the same height below where it started, since gravity pulls each the
//! same: a state carried from step to step, as a system seeded again every frame would show the
//! Table's layout forever.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleRuleInstance, ParticleSources, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_rule_source;
use coollab_formats::shipped_modules;
use glam::DVec2;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{Member, SlotId, SlotType, Table, ValueType};
use std::collections::HashSet;
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (words, table) = words(&mut graph)?;
    let gravity = rule(1, include_str!("../rules/gravity.clbbrick"))?;
    let drag = rule(2, include_str!("../rules/drag.clbbrick"))?;
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![gravity, drag],
                populations: vec![ParticlePopulation {
                    id: UiNodePath::of_ui_node(NodeId::new(0, 3)),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.population()?.connect(words)?;
        let strength = graph.add_node(HirConstant::new(NumberValue(9.81)));
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 1)),
                &SlotId::new("strength")?,
            )?
            .connect(strength)?;
        let down = graph.add_node(HirConstantDyn::new(Value::Direction2D(Direction2DValue(
            DVec2::new(0.0, -1.0),
        ))));
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 1)),
                &SlotId::new("direction")?,
            )?
            .connect(down)?;
        let amount = graph.add_node(HirConstant::new(NumberValue(0.5)));
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 2)),
                &SlotId::new("amount")?,
            )?
            .connect(amount)?;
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

/// `CSV` parsed into a Table, and its type.
fn words(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |id: &str, value_type| -> Result<Member> {
        Ok(Member::deducing_role(
            SlotId::new(id)?,
            SlotType::column_of(value_type),
        ))
    };
    let table = Table::new(
        vec![
            column("text", ValueType::Text)?,
            column("position", ValueType::Vector2)?,
            column("size", ValueType::Vector2)?,
        ],
        vec![],
    )?;
    let mut parse = HirParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table))
}

// The image spans -1 to 1 vertically, and wider horizontally.
const CSV: &str = r"text,position_x,position_y,size_x,size_y
particles,-0.9,0.7,0.24,0.24
fall,0.6,0.8,0.16,0.16
from,-0.2,0.4,0.2,0.2
a,0.9,0.3,0.1,0.1
table,0.1,0.85,0.3,0.3
";
