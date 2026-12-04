//! Boids, a shipped rule (`res/Library`): 400 particles of a Table, spread over the image, each
//! thrown in a direction of its own (Init Velocity at Random), kept in view by Wrap. Each steers
//! by its neighbours, read through the system's grid: frame 0 shows them where the Table put
//! them, frame 1 a step later, frame 60 a second later, each having turned toward the way its
//! neighbours fly. The second run draws the same images: the grid orders every cell's particles
//! the same on every run, so every sum over neighbours is the same.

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
use slots::{Member, SlotId, SlotType, Table, ValueType};
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::Arc;

/// The text of the shipped rule file at `path`, in `res/Library`, without its
/// extension.
macro_rules! shipped {
    ($path:literal) => {
        include_str!(concat!(
            "../../../../../apps/editor/res/Library/Particles/",
            $path,
            ".clbbrick"
        ))
    };
}

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    boids()
}

/// The same flock again, in the same process: it draws the same images.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    boids()
}

fn boids() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (points, table) = points(&mut graph)?;
    let rules = vec![
        rule(1, shipped!("Init Velocity at Random"))?,
        rule(2, shipped!("Boids"))?,
        rule(3, shipped!("Wrap"))?,
    ];
    let particles = {
        let mut system = HirParticleSystem::new(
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
        plug_unwired_value_inputs_with_constants(&mut graph, &mut system)?;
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

/// The shipped rule file `text`, placed by the UiNode `counter`.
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

/// 400 points on a jittered 20 by 20 lattice over the image, each moved off its lattice point by
/// a fixed amount of its own, with a small size, and their Table's type.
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
    let mut csv = String::from("position_x,position_y,size_x,size_y\n");
    for row in 0..20 {
        for column in 0..20 {
            // A wobble of a few hundredths, the same on every run.
            let wobble = |seed: i32| f64::from((row * 7 + column * 13 + seed) % 11 - 5) * 0.012;
            let x = -1.6 + 3.2 * f64::from(column) / 19.0 + wobble(0);
            let y = -0.9 + 1.8 * f64::from(row) / 19.0 + wobble(3);
            writeln!(csv, "{x:.4},{y:.4},0.04,0.04").expect("writing to a String");
        }
    }
    let mut parse = HirParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(csv.into_bytes()))));
    Ok((graph.add_node(parse), table))
}
