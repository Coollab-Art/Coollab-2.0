//! Two placements of one particle scene draw different random numbers: the scene, a population
//! of four points whose rule draws each particle's `lifetime` at its birth, is placed by two
//! UiNodes, which compile into one function the two calls share - their placement, a value each
//! call passes, seeding the draws. Read back as a CSV: in every row, `first` (the first
//! placement's draw) and `second` (the second's) differ. A second run draws the same, the
//! placement coming from the UiNodes' ids alone.

use crate::Result;
use compiler::Callee;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSystem, MinRateFrom, ParticlePopulation, ParticleRuleInstance,
    ParticleSources, reflect_rule,
};
use coollab_formats::read_rule_source;
use coollab_formats::shipped_modules;
use runtime::operations::prelude::DataType;
use runtime::{NodeId, UiNodePath};
use slots::{
    BoundTypes, Bundle, ElementRole, InputSlot, Interface, Member, SlotId, SlotType, Table,
    ValueType,
};
use std::collections::HashSet;
use std::sync::Arc;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    placements()
}

/// The same placements again, in the same process: they draw the same numbers.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    placements()
}

fn placements() -> Result<Box<dyn ErasedHirNode>> {
    let (scene, interface, particle_table) = scene()?;
    let callee = Callee::compiling("a particle scene", scene);
    let mut graph = HirGraph::new();
    let mut placed = Vec::new();
    for counter in [1, 2] {
        let mut call = HirCall::new(
            "particles",
            &interface,
            &BoundTypes::default(),
            callee.clone(),
            UpdateRate::EveryFrame,
        )?;
        call.call_site = Some(UiNodePath::of_ui_node(NodeId::new(0, counter)));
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
        let mut table = HirBundle::new(Bundle::clone(&both));
        for (column, particles, read) in [
            (&element_id.id, &placed[0], &element_id.id),
            (&SlotId::new("first")?, &placed[0], &lifetime.id),
            (&SlotId::new("second")?, &placed[1], &lifetime.id),
        ] {
            let mut member = HirBundleMember::new(Bundle::clone(&particle_table), read)?;
            member.bundle.connect(particles.clone())?;
            table
                .input_pin(column.as_str())?
                .connect(graph.add_node(member))?;
        }
        graph.add_node(table)
    };
    let both_type = DataType::Slot(both.slot_type());
    let read_back = graph.add_node(HirReadBack::of(side_by_side)?);
    let drawn = {
        let mut drawn = HirMatchOption::new(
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
fn scene() -> Result<(HirGraph, Interface, Table)> {
    let mut scene = HirGraph::new();
    let (points, table) = points(&mut scene)?;
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            rules: vec![ParticleRuleInstance {
                id: UiNodePath::of_ui_node(NodeId::new(0, 3)),
                rule: Arc::new(reflect_rule(
                    &read_rule_source(DRAWS, &shipped_modules())?,
                    Dimension::Two,
                )?),
                undriven: HashSet::new(),
                filter: Default::default(),
            }],
            populations: vec![ParticlePopulation {
                id: UiNodePath::of_ui_node(NodeId::new(0, 4)),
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
fn passed_through(data_type: DataType) -> HirGraph {
    let mut graph = HirGraph::new();
    let table = graph.add_parameter_dyn("table", data_type);
    graph.set_output(table);
    graph
}

/// `table` with no row, which stands in until the readback lands: never in a test, which awaits
/// it.
fn empty(table: Table) -> Result<HirGraph> {
    super::no_rows(&table)
}

const DRAWS: &str = r#"```md
Draws each particle's lifetime at its birth.
```

```json5
{outputs: [{role: "init", type: {parameters: [{role: "rng"}], returns: {role: "lifetime"}}}]}
```

```wgsl
import coollab::random::random;

fn init(rng: ptr<function, u32>) -> f32 {
    return random(rng);
}
```
"#;

/// Four points, parsed from a CSV, and their Table's type.
fn points(
    graph: &mut HirGraph,
) -> Result<(
    compiler::pin::OutputPin<compiler::pin::TypedAtConstruction>,
    Table,
)> {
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
