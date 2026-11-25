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

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSystem, MinRateFrom, ParticleSources, ParticleTableSpawner,
};
use compiler::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use compiler::table::DtnSortRows;
use runtime::operations::prelude::DataType;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{Bundle, ElementRole, Member, Role, SlotId, SlotType, Table, TypeKind};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let (rows, rows_table) = rows(&mut graph)?;
    let (first, first_table) = spawned(&mut graph, rows, rows_table, 1)?;
    let (second, second_table) = spawned(&mut graph, first, first_table, 2)?;
    let table_type = second.data_type();
    let read_back = {
        let mut read_back = DtnReadBack::new(table_type.clone())?;
        read_back.data.connect(second)?;
        graph.add_node(read_back)
    };
    let kept = kept_table()?;
    let sorted = {
        let mut sorted = DtnMatchOption::new(
            table_type.clone(),
            DataType::Slot(kept.slot_type()),
            Box::new(weights_and_positions(&second_table, table_type, &kept)?),
            Box::new(empty(&kept)?),
        );
        sorted.option.connect(read_back)?;
        graph.add_node(sorted)
    };
    graph.set_output(sorted);
    Ok(Box::new(graph))
}

/// A pool of no rule spawning a particle per row of `table`, of type `table_type`, at each frame,
/// placed by the UiNode `counter`: its particle Table, and its type.
fn spawned(
    graph: &mut DataGraph,
    table: OutputPin<TypedAtConstruction>,
    table_type: Table,
    counter: u64,
) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let spawner = NodeId::new(0, counter);
    let mut system = DtnParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            table_spawners: vec![ParticleTableSpawner {
                id: UiNodePath::of_ui_node(spawner),
                table: table_type,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )?;
    system
        .table_spawner(&UiNodePath::of_ui_node(spawner))?
        .connect(table)?;
    let particle_table = system.output_table().clone();
    let particles = graph.add_node(system).output_pin_named("particles")?;
    Ok((particles, particle_table))
}

/// What the test keeps of a particle: its `weight` and its `position`.
fn kept_table() -> Result<Table> {
    Table::new(
        vec![
            column("weight", TypeKind::Number, None)?,
            column("position", TypeKind::Vector2, Some(ElementRole::Position))?,
        ],
        vec![],
    )
}

/// The particle Table it is called with, of type `table`, sorted by `weight`, keeping only the
/// columns of `kept`: the others - an `element_id`, an `age` - differ from one run to the next,
/// with the order the GPU appends the particles in.
fn weights_and_positions(table: &Table, table_type: DataType, kept: &Table) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let read_back = graph.add_parameter_dyn("table", table_type);
    let sorted = {
        let mut sorted = DtnSortRows::new(table.clone());
        sorted.table.connect(read_back)?;
        sorted
            .key
            .connect(graph.add_node(DtnConstant::new(TextValue("weight".to_owned()))));
        sorted
            .descending
            .connect(graph.add_node(DtnConstant::new(BoolValue(false))));
        graph.add_node(sorted)
    };
    let mut bundle = DtnBundle::new(Bundle::from(kept.clone()));
    for member in kept.members() {
        let column = {
            let mut column = DtnBundleMember::new(Bundle::from(table.clone()), &member.id)?;
            column.bundle.connect(sorted.clone())?;
            graph.add_node(column)
        };
        bundle.input_pin(member.id.as_str())?.connect(column)?;
    }
    let kept = graph.add_node(bundle);
    graph.set_output(kept);
    Ok(graph)
}

/// A `table` of no row.
fn empty(table: &Table) -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let mut parse = DtnParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(
            b"weight,position_x,position_y".to_vec(),
        ))));
    let empty = graph.add_node(parse);
    graph.set_output(empty);
    Ok(graph)
}

/// The CSV's rows parsed into a Table, and its type.
fn rows(graph: &mut DataGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let table = Table::new(
        vec![
            column("at", TypeKind::Vector2, Some(ElementRole::Position))?,
            column("weight", TypeKind::Number, None)?,
        ],
        vec![],
    )?;
    let mut parse = DtnParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table))
}

fn column(id: &str, kind: TypeKind, role: Option<ElementRole>) -> Result<Member> {
    Ok(Member {
        id: SlotId::new(id)?,
        slot_type: SlotType::column_of(kind),
        role: role.map(Role::Element),
    })
}

const CSV: &str = r"at_x,at_y,weight
-0.5,0,1
0,0.5,2
0.5,0,3
";
