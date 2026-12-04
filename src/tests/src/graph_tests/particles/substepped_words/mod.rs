//! A rule declaring the minimum rate it needs (`min_rate_hz: 60`), stepped at 30 frames per
//! second: each frame runs two substeps of 1/60 s, two dispatches of the update kernel, each
//! writing the attributes in place. The words of a Table oscillate on a spring pulling them to the
//! centre of the image, so stiff that a step of 1/30 s is unstable (the stiffness times the step
//! squared is above 4) and would throw them out of the image, while each step of 1/60 s turns a
//! word's oscillation by 75 degrees. Frame 30, one second in, is 60 substeps, twelve turns and a
//! half: it shows each word mirrored through the centre from where it started.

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
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{Member, SlotId, SlotType, Table, ValueType};
use std::collections::HashSet;
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (words, table) = words(&mut graph)?;
    let spring = rule(1, include_str!("../rules/spring_to_center.clbbrick"))?;
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![spring],
                populations: vec![ParticlePopulation {
                    id: UiNodePath::of_ui_node(NodeId::new(0, 3)),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.population()?.connect(words)?;
        // The semi-implicit Euler step turns the oscillation by `acos(1 - stiffness dt^2 / 2)`.
        let stiffness = 7200.0 * (1.0 - 75_f64.to_radians().cos());
        let stiffness = graph.add_node(HirConstant::new(NumberValue(stiffness)));
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 1)),
                &SlotId::new("stiffness")?,
            )?
            .connect(stiffness)?;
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
