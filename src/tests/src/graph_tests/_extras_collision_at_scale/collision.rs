//! A hundred thousand particles colliding (Particle Collision, a shipped rule), packed so each
//! touches its neighbours, falling (Gravity) and kept in the image (Bounce in Bounds): every step
//! integrates them, builds the grid of the constraints on where they land - as large as their
//! largest extent, computed once, since their Table gives their sizes for good - then runs the four
//! passes of the constraints Particle Collision asks: what the benchmark times, where
//! `_extras_grid_at_scale` times a grid read by a force. The image shows them where their Table
//! puts them.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleRuleInstance, ParticleSources, reflect_rule,
};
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
            "../../../../apps/editor/res/Library/Particles/",
            $path,
            ".clbbrick"
        ))
    };
}

const COLUMNS: u32 = 400;
const ROWS: u32 = 250;
/// Each particle's size, on each side: a little more than the lattice's spacing, so each touches
/// the particles beside it.
const SIZE: f64 = 0.009;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let table = Table::new(
        vec![
            column("position", ValueType::Vector2)?,
            column("size", ValueType::Vector2)?,
        ],
        vec![],
    )?;
    let points = {
        let mut parse = HirParseCsv::new(table.clone())?;
        parse
            .bytes
            .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(csv().into_bytes()))));
        graph.add_node(parse)
    };
    let rules = vec![
        rule(1, shipped!("Gravity"))?,
        rule(2, shipped!("Bounce in Bounds"))?,
        rule(3, shipped!("Particle Collision"))?,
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

fn column(id: &str, value_type: ValueType) -> Result<Member> {
    Ok(Member::deducing_role(
        SlotId::new(id)?,
        SlotType::column_of(value_type),
    ))
}

/// `COLUMNS` by `ROWS` points on a lattice over the image, each `SIZE` large.
fn csv() -> String {
    let mut csv = String::from("position_x,position_y,size_x,size_y\n");
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let x = -1.78 + 3.56 * (f64::from(column) + 0.5) / f64::from(COLUMNS);
            let y = -1.0 + 2.0 * (f64::from(row) + 0.5) / f64::from(ROWS);
            writeln!(csv, "{x:.5},{y:.5},{SIZE},{SIZE}").expect("writing to a String");
        }
    }
    csv
}
