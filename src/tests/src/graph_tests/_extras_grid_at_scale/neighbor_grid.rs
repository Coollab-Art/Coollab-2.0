//! A hundred thousand particles flocking (Boids, a shipped rule), each reading the twenty or so
//! within its radius through the system's grid, which every step builds anew - its keys, their
//! sort and its cells - then traverses: what the benchmark times. The image shows them where
//! their Table puts them, on a jittered lattice over the image, each thrown in a direction of its
//! own.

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
use slots::prelude::*;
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
/// How far Boids reads a particle's neighbours: about twenty of them, at this density.
const NEIGHBOR_RADIUS: f64 = 0.02;
/// How large each particle is drawn, its Table's `size` on each side.
const SPRITE_SIZE: f64 = 0.006;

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
        let boids = &rules[1];
        system
            .rule_input(&boids.id, &SlotId::new("radius")?)?
            .connect(graph.add_node(HirConstant::new(NumberValue(NEIGHBOR_RADIUS))))?;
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

/// `COLUMNS` by `ROWS` points on a jittered lattice over the image, each moved off its lattice
/// point by a fixed amount of its own, drawn `SPRITE_SIZE` large.
fn csv() -> String {
    let mut csv = String::from("position_x,position_y,size_x,size_y\n");
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let wobble = |seed: u32| f64::from((row * 7 + column * 13 + seed) % 11) * 0.0008;
            let x = -1.78 + 3.56 * f64::from(column) / f64::from(COLUMNS) + wobble(0);
            let y = -1.0 + 2.0 * f64::from(row) / f64::from(ROWS) + wobble(3);
            writeln!(csv, "{x:.5},{y:.5},{SPRITE_SIZE},{SPRITE_SIZE}")
                .expect("writing to a String");
        }
    }
    csv
}
