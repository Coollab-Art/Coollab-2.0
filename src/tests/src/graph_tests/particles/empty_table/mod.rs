//! A Table with no row is data like any other - a filter keeping nothing, an empty CSV, a quiet
//! frame's deaths: a particle system reading one runs, and has no particle. Spawned from it, a
//! pool gives birth to none at each frame; as a fixed population, it has none. Both draw nothing:
//! a transparent image, where a single sprite at the centre would mean the room an empty buffer
//! is bound with was read as a row.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleRuleInstance, ParticleSources, ParticleTableSpawner, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_rule_source;
use coollab_formats::shipped_modules;
use runtime::{NodeId, UiNodePath};
use slots::{ElementRole, LeafType, Member, Role, SlotId, SlotType, Table, ValueType};
use std::collections::HashSet;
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

/// A pool spawning a particle per row of the empty Table at each frame.
pub fn test_spawned_from_it() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (rows, table) = empty_table(&mut graph)?;
    let id = UiNodePath::of_ui_node(NodeId::new(0, 2));
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![lifetime()?],
            table_spawners: vec![ParticleTableSpawner {
                id: id.clone(),
                table,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )?;
    system.table_spawner(&id)?.connect(rows)?;
    draw(graph, system)
}

/// A fixed population of a particle per row of the empty Table.
pub fn test_its_population() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (rows, table) = empty_table(&mut graph)?;
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            populations: vec![ParticlePopulation {
                id: UiNodePath::of_ui_node(NodeId::new(0, 2)),
                table,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )?;
    system.population()?.connect(rows)?;
    draw(graph, system)
}

/// `system`'s particles drawn as sprites, the output of `graph`.
fn draw(mut graph: HirGraph, mut system: HirParticleSystem) -> Result<Box<dyn ErasedHirNode>> {
    plug_unwired_value_inputs_with_constants(&mut graph, &mut system)?;
    let particle_table = system.output_table().clone();
    let particles = graph.add_node(system).output_pin_named("particles")?;
    let mut sprites = HirParticleSprites::new(particle_table)?;
    sprites.particles.connect(particles)?;
    plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
    let sprites = graph.add_node(sprites);
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// The shipped Init Lifetime, which a pool's particles need to die.
fn lifetime() -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: UiNodePath::of_ui_node(NodeId::new(0, 1)),
        rule: Arc::new(reflect_rule(
            &read_rule_source(shipped!("Init Lifetime"), &shipped_modules())?,
            Dimension::Two,
        )?),
        undriven: HashSet::new(),
        filter: Default::default(),
    })
}

/// A Table of positions and colours with no row, parsed from a CSV of its header alone, and its
/// type.
fn empty_table(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |id: &str, value_type, role| -> Result<Member> {
        Ok(Member {
            id: SlotId::new(id)?,
            slot_type: match value_type {
                ValueType::Color => SlotType::Leaf(LeafType::list(value_type).with_alpha()),
                _ => SlotType::column_of(value_type),
            },
            role: Some(Role::Element(role)),
        })
    };
    let table = Table::new(
        vec![
            column("at", ValueType::Vector2, ElementRole::Position)?,
            column("tint", ValueType::Color, ElementRole::Color)?,
        ],
        vec![],
    )?;
    let mut parse = HirParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table))
}

const CSV: &str = "at_x,at_y,tint_r,tint_g,tint_b,tint_a\n";
