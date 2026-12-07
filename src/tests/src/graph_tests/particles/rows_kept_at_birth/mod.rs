//! A particle is a snapshot of its row: the role-less columns of a Table changing at each frame
//! stay with the particle each row gave birth to. The first system spawns a particle per row of a
//! CSV at each frame - three rows, each a `position` and a `weight` - none moving, none dying
//! before 5 seconds, so its particle Table grows by three rows a frame, in the order the GPU
//! appends them. The second spawns a particle per row of that Table at each frame, copying its
//! `position` and its `weight`. Read back and sorted by `weight`, each of its particles still pairs
//! its row's weight with its row's position - 1 at the left, 2 in the middle, 3 at the right - as
//! many of each as the first system's rows held one over the frames: 1 at frame 0, 3 at frame 1,
//! 10 at frame 3. Resolving the weight through the row a particle was born of, in the Table's
//! current frame, would pair a weight with another row's position.

use super::{columns_of, read_back_sorted};
use crate::Result;
use crate::graph_tests::particles::ui_node_path;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSystem, MinRateFrom, ParticleSources, ParticleTableSpawner,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use slots::{ElementRole, Member, Role, SlotId, SlotType, Table, ValueType};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (rows, rows_table) = rows(&mut graph)?;
    let (first, first_table) = spawned(&mut graph, rows, rows_table, 1)?;
    let (second, second_table) = spawned(&mut graph, first, first_table, 2)?;
    // Only the `weight` and the `position`: the other columns - an `element_id`, an `age` -
    // differ from one run to the next, with the order the GPU appends the particles in.
    let kept = kept_table()?;
    let weights_and_positions = columns_of(&mut graph, &second, &second_table, &kept)?;
    let sorted = read_back_sorted(&mut graph, weights_and_positions, &kept, "weight")?;
    graph.set_output(sorted);
    Ok(Box::new(graph))
}

/// A pool of no rule spawning a particle per row of `table`, of type `table_type`, at each frame,
/// placed by the UiNode `counter`: its particle Table, and its type.
fn spawned(
    graph: &mut HirGraph,
    table: OutputPin<TypedAtConstruction>,
    table_type: Table,
    counter: u64,
) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let spawner = ui_node_path(counter);
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            table_spawners: vec![ParticleTableSpawner {
                id: spawner.clone(),
                table: table_type,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )?;
    system.table_spawner(&spawner)?.connect(table)?;
    let particle_table = system.output_table().clone();
    let particles = graph.add_node(system).output_pin_named("particles")?;
    Ok((particles, particle_table))
}

/// What the test keeps of a particle: its `weight` and its `position`.
fn kept_table() -> Result<Table> {
    Table::new(
        vec![
            column("weight", ValueType::Number, None)?,
            column("position", ValueType::Vector2, Some(ElementRole::Position))?,
        ],
        vec![],
    )
}

/// The CSV's rows parsed into a Table, and its type.
fn rows(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let table = Table::new(
        vec![
            column("at", ValueType::Vector2, Some(ElementRole::Position))?,
            column("weight", ValueType::Number, None)?,
        ],
        vec![],
    )?;
    let mut parse = HirParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table))
}

fn column(id: &str, value_type: ValueType, role: Option<ElementRole>) -> Result<Member> {
    Ok(Member {
        id: SlotId::new(id)?,
        slot_type: SlotType::column_of(value_type),
        role: role.map(Role::Element),
    })
}

const CSV: &str = r"at_x,at_y,weight
-0.5,0,1
0,0.5,2
0.5,0,3
";
