//! Wrap, a shipped rule (`res/Library`): ten particles of a Table, each thrown in a
//! direction of its own at the same speed (Init Velocity at Random), kept in a square box in the
//! middle of the image - one leaving it by a side comes back by the opposite one. Frame 60 shows
//! every particle still in the box, a second later: each has travelled further than the box is
//! wide, so without the rule all would have left it.

use crate::Result;
use crate::graph_tests::particles::{
    draw, number, percentage, rule_instance, set_rule_inputs, ui_node_path, vector,
};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::ParticleShape;
use compiler::particles::{
    Dimension, HirParticleSystem, MinRateFrom, ParticlePopulation, ParticleSources,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use slots::{Member, SlotId, SlotType, Table, ValueType};
use std::sync::Arc;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    wrapping()
}

/// The same system again, in the same process: it draws the same image.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    wrapping()
}

fn wrapping() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (points, table) = points(&mut graph)?;
    let velocity = rule_instance(1, shipped!("Init Velocity at Random"))?;
    let wrap = rule_instance(2, shipped!("Wrap"))?;
    let rules = vec![velocity, wrap];
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: rules.clone(),
                populations: vec![ParticlePopulation {
                    id: ui_node_path(3),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.population()?.connect(points)?;
        set_rule_inputs(
            &mut graph,
            &mut system,
            [
                (1, "speed", number(1.8)),
                (1, "speed_variation", percentage(0.0)),
                (2, "size", vector(1.4, 1.4)),
            ],
        )?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut system)?;
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    let sprites = draw(&mut graph, particles, particle_table, ParticleShape::Disk)?;
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// Points parsed from `CSV`, each with its size, and their Table's type.
fn points(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |id: &str, value_type| -> Result<Member> {
        Ok(Member::deducing_role(
            SlotId::new(id)?,
            SlotType::column_of(value_type),
        ))
    };
    let table = Table::new(
        vec![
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

const CSV: &str = r"position_x,position_y,size_x,size_y
-0.6,0.3,0.1,0.1
-0.3,0.5,0.1,0.1
0,0.2,0.1,0.1
0.3,0.6,0.1,0.1
0.6,0.4,0.1,0.1
-0.5,-0.2,0.1,0.1
-0.1,-0.4,0.1,0.1
0.2,-0.1,0.1,0.1
0.5,-0.3,0.1,0.1
0.1,0.4,0.1,0.1
";
