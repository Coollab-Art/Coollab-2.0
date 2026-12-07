//! `random(rng)` in rule code: each output of each rule instance draws from a stream of its own, per
//! particle, seeded anew each step. Two instances of one rule draw at birth, each writing its
//! first draw into a column of its own - `lifetime` for the first, `rotation` for the second, each
//! leaving the other's undriven - and the first draws again each step into `opacity`, from its
//! `evolve`. Four particles of a fixed population, read back as a CSV: in every row the three
//! columns differ, and the rows differ from each other; from frame to frame `opacity` changes
//! while `lifetime` and `rotation` stay what the particle drew at its birth. A draw is integer
//! arithmetic turned into a float by a power of two, so the CSV compares exactly on every GPU,
//! and a second run of the same graph draws the same.

use super::columns_of;
use crate::Result;
use crate::graph_tests::particles::{rule_instance, ui_node_path};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSystem, MinRateFrom, ParticlePopulation, ParticleRuleInstance,
    ParticleSources,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use slots::{ElementRole, Member, SlotId, SlotType, Table, ValueType};
use std::collections::HashSet;
use std::sync::Arc;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    random_streams()
}

/// The same system again, in the same process: it draws the same numbers.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    random_streams()
}

fn random_streams() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (points, table) = points(&mut graph)?;
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![
                    rule(1, HashSet::from([ElementRole::Rotation]))?,
                    rule(
                        2,
                        HashSet::from([ElementRole::Lifetime, ElementRole::Opacity]),
                    )?,
                ],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(3),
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
    let columns: Vec<Member> = [
        ElementRole::Id,
        ElementRole::Lifetime,
        ElementRole::Rotation,
        ElementRole::Opacity,
    ]
    .into_iter()
    .map(|role| particle_table.column_with_role(role).cloned())
    .collect::<Option<_>>()
    .expect("the system stores an id and what it drew");
    let drawn = columns_of(
        &mut graph,
        &particles,
        &particle_table,
        &Table::new(columns, Vec::new())?,
    )?;
    let read_back = graph.add_node(HirReadBack::of(drawn)?);
    graph.set_output(read_back);
    Ok(Box::new(graph))
}

/// The rule drawing at birth and at each step, placed by the UiNode `counter`, the roles
/// `undriven` left to the other instance.
fn rule(counter: u64, undriven: HashSet<ElementRole>) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        undriven,
        ..rule_instance(counter, DRAWS)?
    })
}

const DRAWS: &str = r"```md
Draws a number at birth into `lifetime` and `rotation`, and one each step into `opacity`.
```

```json5
{
    outputs: [
        {role: 'init', type: {parameters: [{role: 'rng'}], returns: {members: [{role: 'lifetime'}, {role: 'rotation', unit: 'Radians'}]}}},
        {role: 'evolve', type: {parameters: [{role: 'rng'}], returns: {role: 'opacity'}}},
    ],
}
```

```wgsl
import coollab::random::random;

struct Born { lifetime: f32, rotation: f32 }

fn init(rng: ptr<function, u32>) -> Born {
    let drawn = random(rng);
    return Born(drawn, drawn);
}

fn evolve(rng: ptr<function, u32>) -> f32 {
    return random(rng);
}
```
";

/// Four points, parsed from a CSV, and their Table's type.
fn points(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let table = Table::new(
        vec![Member::deducing_role(
            SlotId::new("position")?,
            SlotType::column_of(ValueType::Vector2),
        )],
        vec![],
    )?;
    let mut parse = HirParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table))
}

const CSV: &str = r"position_x,position_y
0,0
0.5,0
0,0.5
0.5,0.5
";
