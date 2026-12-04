//! An Init rule giving each particle its first velocity, at seeding: the words of a Table, each
//! thrown sideways as it is born, then pulled down by a weak gravity. Frame 30 shows each word half
//! a second along a parabola, about 0.3 to the right of where it started and a quarter below it -
//! which only a velocity the seeding kernel gave can do, since nothing else pushes sideways:
//! without the Init rule, the words would fall straight down.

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
    let init_velocity = rule(2, include_str!("../rules/init_velocity.clbbrick"))?;
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![gravity, init_velocity],
                populations: vec![ParticlePopulation {
                    id: UiNodePath::of_ui_node(NodeId::new(0, 3)),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.population()?.connect(words)?;
        let strength = graph.add_node(HirConstant::new(NumberValue(2.0)));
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
        let speed = graph.add_node(HirConstant::new(NumberValue(0.6)));
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 2)),
                &SlotId::new("speed")?,
            )?
            .connect(speed)?;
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
