//! The random built-ins draw what their names say: each of four particles draws 2000 points of
//! each at its birth and checks how they spread - `random_in_ball()` uniform in the unit disk, its
//! mean squared distance 1/2; `random_in_box()` uniform over [-1, 1], its mean 0 and its mean square
//! 1/3 on each axis, never outside; `random_direction()` of length 1 - writing 1 into a column where
//! they do, 0 where not. Read back as a CSV: every flag 1. The flags, not the means, are read back,
//! so the CSV compares exactly on every GPU, whose `sqrt` and `cos` round apart. 2D only: a fixed
//! population's 3D positions are no state yet.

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

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let (points, table) = points(&mut graph)?;
    let particles = {
        let mut system = DtnParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![ParticleRuleInstance {
                    id: UiNodePath::of_ui_node(NodeId::new(0, 1)),
                    rule: Arc::new(reflect_rule(&read_particle_rule(CHECKS)?.source)?),
                    undriven: HashSet::new(),
                    filter: Default::default(),
                }],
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
    // `lifetime` says whether `random_in_ball()` is uniform, `radius` `random_in_box()`,
    // `opacity` whether `random_direction()` is of length 1.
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

const CHECKS: &str = r"```md
Draws 2000 points of each distribution at birth, writing 1 into a column where they are spread as
they should be, 0 where not.
```

```json5
{}
```

```wgsl
struct InitOut { lifetime: f32, radius: f32, opacity: f32 }

fn init() -> InitOut {
    let draws = 2000.0;
    var ball_distance_squared = 0.0;
    var box_sum = Vec();
    var box_squares = Vec();
    var box_outside = false;
    var direction_off = 0.0;
    for (var i = 0; i < 2000; i += 1) {
        let in_ball = random_in_ball();
        ball_distance_squared += dot(in_ball, in_ball);
        let in_box = random_in_box();
        box_sum += in_box;
        box_squares += in_box * in_box;
        box_outside = box_outside || any(abs(in_box) > Vec(1.0));
        direction_off = max(direction_off, abs(length(random_direction()) - 1.0));
    }
    // Uniform in the unit disk: a mean squared distance of 1/2. Uniform over [-1, 1]: a mean of 0
    // and a mean square of 1/3 on each axis. Each mean of 2000 draws is within 0.03 of its own.
    let ball = abs(ball_distance_squared / draws - 0.5) < 0.03;
    let box = all(abs(box_sum / draws) < Vec(0.05))
        && all(abs(box_squares / draws - 1.0 / 3.0) < Vec(0.03)) && !box_outside;
    let direction = direction_off < 1e-4;
    return InitOut(select(0.0, 1.0, ball), select(0.0, 1.0, box), select(0.0, 1.0, direction));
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
