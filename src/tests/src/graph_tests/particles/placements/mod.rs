//! Two placements of one particle scene draw different random numbers: the scene, a population
//! of four points whose rule draws each particle's `lifetime` at its birth, is placed by two
//! UiNodes, which compile into one function the two calls share - their placement, a value each
//! call passes, seeding the draws. Read back as a CSV: in every row, `first` (the first
//! placement's draw) and `second` (the second's) differ. A second run draws the same, the
//! placement coming from the UiNodes' ids alone.

use crate::Result;
use compiler::Callee;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSystem, MemberId, MinRateFrom, ParticlePopulation, ParticleRuleInstance,
    ParticleSources, reflect_rule,
};
use compiler::pin::InputPinGroup;
use coollab_formats::read_particle_rule;
use runtime::operations::prelude::DataType;
use runtime::{CallSite, NodeId};
use slots::{
    BoundTypes, ElementRole, InputSlot, Interface, Member, SlotId, SlotType, Table, TypeKind,
};
use std::collections::HashSet;
use std::sync::Arc;

pub fn test_first_run() -> Result<Box<dyn ErasedDataNode>> {
    placements()
}

/// The same placements again, in the same process: they draw the same numbers.
pub fn test_second_run() -> Result<Box<dyn ErasedDataNode>> {
    placements()
}

fn placements() -> Result<Box<dyn ErasedDataNode>> {
    let (scene, interface, particle_table) = scene()?;
    let callee = Callee::compiling("a particle scene", scene);
    let mut graph = DataGraph::new();
    let mut placed = Vec::new();
    for counter in [1, 2] {
        let mut call = DtnCall::new(
            "particles",
            &interface,
            &BoundTypes::default(),
            callee.clone(),
            UpdateRate::EveryFrame,
        )?;
        call.call_site = Some(CallSite::of_ui_node(NodeId::new(0, counter)));
        placed.push(graph.add_node(call).output_pin()?);
    }
    let lifetime = particle_table
        .column_with_role(ElementRole::Lifetime)
        .expect("the system stores the lifetime it drew");
    let renamed = |id: &str| -> Result<Member> {
        Ok(Member {
            id: SlotId::new(id)?,
            role: None,
            ..lifetime.clone()
        })
    };
    let element_id = particle_table
        .column_with_role(ElementRole::Id)
        .expect("the system stores an id")
        .clone();
    let both = Table::new(
        vec![element_id.clone(), renamed("first")?, renamed("second")?],
        Vec::new(),
    )?;
    let side_by_side = {
        let mut table = DtnBundle::new(slots::Bundle::clone(&both));
        for (column, particles, read) in [
            (&element_id.id, &placed[0], &element_id.id),
            (&SlotId::new("first")?, &placed[0], &lifetime.id),
            (&SlotId::new("second")?, &placed[1], &lifetime.id),
        ] {
            let mut member = DtnBundleMember::new(slots::Bundle::clone(&particle_table), read)?;
            member.bundle.connect(particles.clone())?;
            table
                .input_pin(column.as_str())?
                .connect(graph.add_node(member))?;
        }
        graph.add_node(table)
    };
    let both_type = DataType::Slot(both.slot_type());
    let read_back = {
        let mut read_back = DtnReadBack::new(both_type.clone())?;
        read_back.data.connect(side_by_side)?;
        graph.add_node(read_back)
    };
    let drawn = {
        let mut drawn = DtnMatchOption::new(
            both_type.clone(),
            both_type.clone(),
            Box::new(passed_through(both_type)),
            Box::new(empty(both)?),
        );
        drawn.option.connect(read_back)?;
        graph.add_node(drawn)
    };
    graph.set_output(drawn);
    Ok(Box::new(graph))
}

/// The particle scene: four points, each drawing its lifetime at its birth; its interface, the
/// roles it reads in and its particle Table out; and that Table.
fn scene() -> Result<(DataGraph, Interface, Table)> {
    let mut scene = DataGraph::new();
    let (points, table) = points(&mut scene)?;
    let mut system = DtnParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![ParticleRuleInstance {
                id: MemberId::of_ui_node(NodeId::new(0, 3)),
                rule: Arc::new(reflect_rule(&read_particle_rule(DRAWS)?.source)?),
                undriven: HashSet::new(),
                filter: Default::default(),
            }],
            populations: vec![ParticlePopulation {
                id: MemberId::of_ui_node(NodeId::new(0, 4)),
                table,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )?;
    system.population()?.connect(points)?;
    let particle_table = system.output_table().clone();
    let outputs = system.readable_outputs().to_vec();
    let particles = scene.add_node(system).output_pin_named("particles")?;
    scene.add_output("particles", particles);
    let interface = Interface {
        inputs: (scene.role_parameters().into_iter())
            .map(|role| InputSlot::of_inherited_role(role.clone()))
            .collect(),
        outputs,
        functions: Vec::new(),
    };
    Ok((scene, interface, particle_table))
}

/// What it is called with.
fn passed_through(data_type: DataType) -> DataGraph {
    let mut graph = DataGraph::new();
    let table = graph.add_parameter_dyn("table", data_type);
    graph.set_output(table);
    graph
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

const DRAWS: &str = r"```md
Draws each particle's lifetime at its birth.
```

```json5
{}
```

```wgsl
struct InitOut { lifetime: f32 }

fn init() -> InitOut {
    return InitOut(random());
}
```
";

/// Four points, parsed from a CSV, and their Table's type.
fn points(
    graph: &mut DataGraph,
) -> Result<(
    compiler::pin::OutputPin<compiler::pin::TypedAtConstruction>,
    Table,
)> {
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
