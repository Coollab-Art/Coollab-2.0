//! Boids, a shipped rule (`res/Library`): 400 particles of a Table, spread over the image, each
//! thrown in a direction of its own (Init Velocity at Random), kept in view by Wrap. Each steers
//! by its neighbours, read through the system's grid: frame 0 shows them where the Table put
//! them, frame 1 a step later, frame 60 a second later, each having turned toward the way its
//! neighbours fly. The second run draws the same images: the grid orders every cell's particles
//! the same on every run, so every sum over neighbours is the same.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSprites, DtnParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleRuleInstance, ParticleSources, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_particle_rule;
use runtime::{NodeId, UiNodePath};
use slots::{Member, SlotId, SlotType, Table, TypeKind};
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::Arc;

/// The text of the shipped rule file at `path`, in `res/Library`, without its
/// extension.
macro_rules! shipped {
    ($path:literal) => {
        include_str!(concat!(
            "../../../../../apps/editor/res/Library/Particle Rules/",
            $path,
            ".clbparticlerule"
        ))
    };
}

pub fn test_first_run() -> Result<Box<dyn ErasedDataNode>> {
    boids()
}

/// The same flock again, in the same process: it draws the same images.
pub fn test_second_run() -> Result<Box<dyn ErasedDataNode>> {
    boids()
}

fn boids() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let (points, table) = points(&mut graph)?;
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
                let value = input
                    .default
                    .clone()
                    .expect("a shipped rule's input has a default");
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

/// 400 points on a 20 by 20 grid over the image, each moved off its node by a fixed amount of
/// its own, with a small radius, and their Table's type.
fn points(graph: &mut DataGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |id: &str, kind| -> Result<Member> {
        Ok(Member {
            id: SlotId::new(id)?,
            slot_type: SlotType::column_of(kind),
            role: None,
        })
    };
    let table = Table::new(
        vec![
            column("position", TypeKind::Vector2)?,
            column("radius", TypeKind::Number)?,
        ],
        vec![],
    )?;
    let mut csv = String::from("position_x,position_y,radius\n");
    for row in 0..20 {
        for column in 0..20 {
            // A wobble of a few hundredths, the same on every run.
            let wobble = |seed: i32| f64::from((row * 7 + column * 13 + seed) % 11 - 5) * 0.012;
            let x = -1.6 + 3.2 * f64::from(column) / 19.0 + wobble(0);
            let y = -0.9 + 1.8 * f64::from(row) / 19.0 + wobble(3);
            writeln!(csv, "{x:.4},{y:.4},0.02").expect("writing to a String");
        }
    }
    let mut parse = DtnParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(csv.into_bytes()))));
    Ok((graph.add_node(parse), table))
}
