//! `random()` in rule code: each stage of each rule instance draws from a stream of its own, per
//! particle, seeded anew each step. Two instances of one rule draw at birth, each writing its
//! first draw into a column of its own - `lifetime` for the first, `radius` for the second, each
//! leaving the other's undriven - and the first draws again each step into `opacity`, from its
//! `evolve`. Four particles of a fixed population, read back as a CSV: in every row the three
//! columns differ, and the rows differ from each other; from frame to frame `opacity` changes
//! while `lifetime` and `radius` stay what the particle drew at its birth. A draw is integer
//! arithmetic turned into a float by a power of two, so the CSV compares exactly on every GPU,
//! and a second run of the same graph draws the same.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSystem, MinRateFrom, ParticlePopulation, ParticleRuleInstance,
    ParticleSources, reflect_rule,
};
use compiler::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use coollab_formats::read_particle_rule;
use runtime::operations::prelude::DataType;
use runtime::{NodeId, UiNodePath};
use slots::{ElementRole, Member, SlotId, SlotType, Table, TypeKind};
use std::collections::HashSet;
use std::sync::Arc;

pub fn test_first_run() -> Result<Box<dyn ErasedDataNode>> {
    random_streams()
}

/// The same system again, in the same process: it draws the same numbers.
pub fn test_second_run() -> Result<Box<dyn ErasedDataNode>> {
    random_streams()
}

fn random_streams() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let (points, table) = points(&mut graph)?;
    let particles = {
        let mut system = DtnParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![
                    rule(1, HashSet::from([ElementRole::Radius]))?,
                    rule(
                        2,
                        HashSet::from([ElementRole::Lifetime, ElementRole::Opacity]),
                    )?,
                ],
                populations: vec![ParticlePopulation {
                    id: UiNodePath::of_ui_node(NodeId::new(0, 3)),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.population()?.connect(points)?;
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    let particles_type = particles.data_type();
    let read_back = {
        let mut read_back = DtnReadBack::new(particles_type.clone())?;
        read_back.data.connect(particles)?;
        graph.add_node(read_back)
    };
    let columns: Vec<Member> = [
        ElementRole::Id,
        ElementRole::Lifetime,
        ElementRole::Radius,
        ElementRole::Opacity,
    ]
    .into_iter()
    .map(|role| particle_table.column_with_role(role).cloned())
    .collect::<Option<_>>()
    .expect("the system stores an id and what it drew");
    let drawn = {
        let drawn_table = Table::new(columns, Vec::new())?;
        let mut drawn = DtnMatchOption::new(
            particles_type.clone(),
            DataType::Slot(drawn_table.slot_type()),
            Box::new(draws(&particle_table, particles_type, &drawn_table)?),
            Box::new(empty(drawn_table)?),
        );
        drawn.option.connect(read_back)?;
        graph.add_node(drawn)
    };
    graph.set_output(drawn);
    Ok(Box::new(graph))
}

/// The `drawn` columns of the particle Table it is called with.
fn draws(particle_table: &Table, particles_type: DataType, drawn: &Table) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let particles = graph.add_parameter_dyn("particles", particles_type);
    let draws = {
        let mut table = DtnBundle::new(slots::Bundle::clone(drawn));
        for column in drawn.columns() {
            let mut member =
                DtnBundleMember::new(slots::Bundle::clone(particle_table), &column.id)?;
            member.bundle.connect(particles.clone())?;
            table
                .input_pin(column.id.as_str())?
                .connect(graph.add_node(member))?;
        }
        graph.add_node(table)
    };
    graph.set_output(draws);
    Ok(graph)
}

/// `table` with no row, which stands in until the readback lands: never in a test, which awaits
/// it.
fn empty(table: Table) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let header: Vec<&str> = (table.columns()).map(|column| column.id.as_str()).collect();
    let bytes = Arc::new(header.join(",").into_bytes());
    let mut parse = DtnParseCsv::new(table)?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(bytes)));
    let empty = graph.add_node(parse);
    graph.set_output(empty);
    Ok(graph)
}

/// The rule drawing at birth and at each step, placed by the UiNode `counter`, the roles
/// `undriven` left to the other instance.
fn rule(counter: u64, undriven: HashSet<ElementRole>) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: UiNodePath::of_ui_node(NodeId::new(0, counter)),
        rule: Arc::new(reflect_rule(&read_particle_rule(DRAWS)?.source)?),
        undriven,
        filter: Default::default(),
    })
}

const DRAWS: &str = r"```md
Draws a number at birth into `lifetime` and `radius`, and one each step into `opacity`.
```

```json5
{}
```

```wgsl
struct InitOut { lifetime: f32, radius: f32 }
struct EvolveOut { opacity: f32 }

fn init() -> InitOut {
    let drawn = random();
    return InitOut(drawn, drawn);
}

fn evolve() -> EvolveOut {
    return EvolveOut(random());
}
```
";

/// Four points, parsed from a CSV, and their Table's type.
fn points(graph: &mut DataGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let table = Table::new(
        vec![Member {
            id: SlotId::new("position")?,
            slot_type: SlotType::column_of(TypeKind::Vector2),
            role: None,
        }],
        vec![],
    )?;
    let mut parse = DtnParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table))
}

const CSV: &str = r"position_x,position_y
0,0
0.5,0
0,0.5
0.5,0.5
";
