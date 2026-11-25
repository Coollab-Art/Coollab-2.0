//! A hundred thousand particles flocking (Boids, a shipped rule), each reading the twenty or so
//! within its radius through the system's grid, which every step builds anew - its keys, their
//! sort and its cells - then traverses: what the benchmark times. The image shows them where
//! their Table puts them, on a jittered grid over the image, each thrown in a direction of its
//! own.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSprites, DtnParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleRuleInstance, ParticleSources, reflect_rule,
};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_particle_rule;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{Member, SlotId, SlotType, Table, TypeKind};
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::Arc;

/// The text of the shipped rule file at `path`, in `res/Library`, without its
/// extension.
macro_rules! shipped {
    ($path:literal) => {
        include_str!(concat!(
            "../../../../apps/editor/res/Library/Particle Rules/",
            $path,
            ".clbparticlerule"
        ))
    };
}

const COLUMNS: u32 = 400;
const ROWS: u32 = 250;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let table = Table::new(
        vec![
            column("position", TypeKind::Vector2)?,
            column("radius", TypeKind::Number)?,
        ],
        vec![],
    )?;
    let points = {
        let mut parse = DtnParseCsv::new(table.clone())?;
        parse
            .bytes
            .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(csv().into_bytes()))));
        graph.add_node(parse)
    };
    let rules = vec![
        rule(1, shipped!("Init Velocity at Random"))?,
        rule(2, shipped!("Boids"))?,
        rule(3, shipped!("Wrap"))?,
    ];
    let particles = {
        let mut system = DtnParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: rules.clone(),
                populations: vec![ParticlePopulation {
                    id: UiNodePath::of_ui_node(NodeId::new(0, 4)),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.population()?.connect(points)?;
        for rule in &rules {
            let inputs = rule.rule.inputs(Dimension::Two).unwrap_or_default();
            for input in inputs.iter().filter(|input| !input.contract.compile_time) {
                let value = match input.contract.id.as_str() {
                    // About twenty neighbours each, at this density.
                    "radius" => Value::Number(NumberValue(0.02)),
                    _ => input
                        .default
                        .clone()
                        .expect("a shipped rule's input has a default"),
                };
                system
                    .rule_input(&rule.id, &input.contract.id)?
                    .connect(graph.add_node(DtnConstantDyn::new(value)))?;
            }
        }
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    let sprites = {
        let mut sprites = DtnParticleSprites::new(particle_table)?;
        sprites.particles.connect(particles)?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// The shipped rule file `text`, placed by the UiNode `counter`.
fn rule(counter: u64, text: &str) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: UiNodePath::of_ui_node(NodeId::new(0, counter)),
        rule: Arc::new(reflect_rule(&read_particle_rule(text)?.source)?),
        undriven: HashSet::new(),
        filter: Default::default(),
    })
}

fn column(id: &str, kind: TypeKind) -> Result<Member> {
    Ok(Member {
        id: SlotId::new(id)?,
        slot_type: SlotType::column_of(kind),
        role: None,
    })
}

/// `COLUMNS` by `ROWS` points over the image, each moved off its node by a fixed amount of its
/// own, with a tiny radius.
fn csv() -> String {
    let mut csv = String::from("position_x,position_y,radius\n");
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let wobble = |seed: u32| f64::from((row * 7 + column * 13 + seed) % 11) * 0.0008;
            let x = -1.78 + 3.56 * f64::from(column) / f64::from(COLUMNS) + wobble(0);
            let y = -1.0 + 2.0 * f64::from(row) / f64::from(ROWS) + wobble(3);
            writeln!(csv, "{x:.5},{y:.5},0.003").expect("writing to a String");
        }
    }
    csv
}
