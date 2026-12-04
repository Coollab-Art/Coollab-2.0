//! The grid finds exactly the particles within a neighbour rule's radius: 1000 particles at
//! random positions, each carrying in its `rotation` how many others are within 1/16 of it,
//! counted on the CPU by comparing every pair. A neighbour rule counts them through the grid and
//! writes 1 into `opacity` where both counts agree, 0 where not. Read back as a CSV: every flag
//! 1 - a neighbour missed, or one counted twice (two cells around a particle hashing to one
//! entry), would leave a 0. Every position is a multiple of 1/1024 and the radius 1/16, so every
//! squared distance is exact in `f32`, on the CPU and on any GPU: both sides compare the same
//! numbers. In a fixed population, and in a pool - a Table spawner giving birth to the rows -
//! whose grid sorts by `element_id` too.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSystem, MinRateFrom, ParticlePopulation, ParticleRuleInstance,
    ParticleSources, ParticleTableSpawner, reflect_rule,
};
use coollab_formats::read_rule_source;
use coollab_formats::shipped_modules;
use runtime::operations::prelude::DataType;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{ElementRole, Member, SlotId, SlotType, Table, ValueType};
use std::collections::HashSet;
use std::fmt::Write;
use std::sync::Arc;

const PARTICLES: usize = 1000;
const REACH: f32 = 1.0 / 16.0;

pub fn test_in_a_population() -> Result<Box<dyn ErasedHirNode>> {
    neighbors_found(false)
}

pub fn test_in_a_pool() -> Result<Box<dyn ErasedHirNode>> {
    neighbors_found(true)
}

fn neighbors_found(in_a_pool: bool) -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let table = Table::new(
        vec![
            column("position", ValueType::Vector2)?,
            column("rotation", ValueType::Number)?,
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
    let counter = ParticleRuleInstance {
        id: UiNodePath::of_ui_node(NodeId::new(0, 1)),
        rule: Arc::new(reflect_rule(
            &read_rule_source(COUNTER, &shipped_modules())?,
            Dimension::Two,
        )?),
        undriven: HashSet::new(),
        filter: Default::default(),
    };
    let rows = UiNodePath::of_ui_node(NodeId::new(0, 2));
    let particles = {
        let mut sources = ParticleSources {
            rules: vec![counter.clone()],
            ..ParticleSources::default()
        };
        if in_a_pool {
            sources.table_spawners.push(ParticleTableSpawner {
                id: rows.clone(),
                table,
            });
        } else {
            sources.populations.push(ParticlePopulation {
                id: rows.clone(),
                table,
            });
        }
        let mut system = HirParticleSystem::new(Dimension::Two, sources, MinRateFrom::Rules)?;
        if in_a_pool {
            system.table_spawner(&rows)?.connect(points)?;
        } else {
            system.population()?.connect(points)?;
        }
        system
            .rule_input(&counter.id, &SlotId::new("reach")?)?
            .connect(graph.add_node(HirConstant::new(NumberValue(f64::from(REACH)))))?;
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    let particles_type = particles.pin_type().into_data_type()?;
    let read_back = graph.add_node(HirReadBack::of(particles)?);
    let flags = {
        let flag = (particle_table
            .column_with_role(ElementRole::Opacity)
            .cloned())
        .expect("the counter writes `opacity`");
        let flags_table = Table::new(vec![flag], Vec::new())?;
        let mut flags = HirMatchOption::new(
            particles_type.clone(),
            DataType::Slot(flags_table.slot_type()),
            Box::new(flags_of(&particle_table, particles_type, &flags_table)?),
            Box::new(empty(flags_table)?),
        );
        flags.option.connect(read_back)?;
        graph.add_node(flags)
    };
    graph.set_output(flags);
    Ok(Box::new(graph))
}

/// Counts each particle's neighbours through the grid, and flags whether they are as many as the
/// CPU counted. Both ride on roles, the only fields a Table gives and a readback reads: the CPU's
/// count arrives in `rotation`, the flag leaves in `opacity` - no Table's column feeds a custom
/// attribute, and none reaches the particle Table yet.
const COUNTER: &str = r#"```md
Writes 1 into `opacity` where a particle has as many neighbours within Reach as its `rotation` says, 0 where not.
```

```json5
{
    inputs: [{id: "reach", type: {value_type: "Number"}, default: 0.0625}],
    outputs: [
        {role: "interact", type: {parameters: [{role: "position"}, {id: "other_position", role: "position", of: "other"}]}, interact: {needs: {neighbors: {reach: {radius: "reach"}}}}},
        {role: "force", type: {parameters: [{role: "rotation", unit: "Radians"}, {id: "neighbors", role: "interact"}], returns: {members: [{role: "force"}, {role: "opacity"}]}}},
    ],
}
```

```wgsl
struct Found { count: f32 }
fn interact(position: Vector, other_position: Vector) -> Found { return Found(1.0); }

struct Pushed { force: Vector, opacity: f32 }
fn force(rotation: f32, neighbors: Found) -> Pushed {
    return Pushed(Vector(), select(0.0, 1.0, neighbors.count == rotation));
}
```
"#;

/// `PARTICLES` positions, each a multiple of 1/1024 in [-1, 1], drawn from a fixed sequence, and
/// how many others are within `REACH` of each, as a CSV.
fn csv() -> String {
    let mut state = 12345u64;
    let mut coordinate = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let steps = i32::try_from((state >> 33) % 2049).expect("below 2049") - 1024;
        f64::from(steps) / 1024.0
    };
    let positions: Vec<(f64, f64)> = (0..PARTICLES)
        .map(|_| (coordinate(), coordinate()))
        .collect();
    let mut csv = String::from("position_x,position_y,rotation\n");
    for (index, &(x, y)) in positions.iter().enumerate() {
        let neighbors = (positions.iter().enumerate())
            .filter(|&(other, &(other_x, other_y))| {
                // In `f32`, as the GPU measures it: exact for these numbers.
                let offset = (other_x as f32 - x as f32, other_y as f32 - y as f32);
                other != index && offset.0 * offset.0 + offset.1 * offset.1 < REACH * REACH
            })
            .count();
        writeln!(csv, "{x},{y},{neighbors}").expect("writing to a String");
    }
    csv
}

fn column(id: &str, value_type: ValueType) -> Result<Member> {
    Ok(Member::deducing_role(
        SlotId::new(id)?,
        SlotType::column_of(value_type),
    ))
}

/// The `flags` columns of the particle Table it is called with.
fn flags_of(particle_table: &Table, particles_type: DataType, flags: &Table) -> Result<HirGraph> {
    let mut graph = HirGraph::new();
    let particles = graph.add_parameter_dyn("particles", particles_type);
    let table = {
        let mut table = HirBundle::new(slots::Bundle::clone(flags));
        for column in flags.columns() {
            let mut member =
                HirBundleMember::new(slots::Bundle::clone(particle_table), &column.id)?;
            member.bundle.connect(particles.clone())?;
            table
                .input_pin(column.id.as_str())?
                .connect(graph.add_node(member))?;
        }
        graph.add_node(table)
    };
    graph.set_output(table);
    Ok(graph)
}

/// `table` with no row, which stands in until the readback lands: never in a test, which awaits
/// it.
fn empty(table: Table) -> Result<HirGraph> {
    super::no_rows(&table)
}
