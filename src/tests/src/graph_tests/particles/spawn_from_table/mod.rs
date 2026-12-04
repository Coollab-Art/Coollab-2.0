//! Spawn from Table into a pool: a particle per row of a Table at each frame, its `position` and
//! `color` columns each particle's starting values, the shipped Init Velocity at Random throwing
//! each, Gravity pulling it down, Init Lifetime killing it after 0.6 seconds. Five fountains of
//! sparks, one per row, each its row's colour: frame 0 shows five dots, the newborns at their rows;
//! frame 20 and frame 40 each fountain grown into a falling plume around its row, as many sparks as
//! frames lived, no plume of the wrong colour nor at a place no row names. The Table's role-less
//! `weight` column is copied into each particle at its birth, unread by the sprites.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticleRuleInstance,
    ParticleSources, ParticleTableSpawner, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_rule_source;
use coollab_formats::shipped_modules;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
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

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    spawn_from_table()
}

/// The same system again, in the same process: it draws the same image.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    spawn_from_table()
}

fn spawn_from_table() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (rows, table) = rows(&mut graph)?;
    let velocity = rule(1, shipped!("Init Velocity at Random"))?;
    let gravity = rule(2, shipped!("Gravity"))?;
    let lifetime = rule(3, shipped!("Init Lifetime"))?;
    let spawner = NodeId::new(0, 4);
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![velocity, gravity, lifetime],
                table_spawners: vec![ParticleTableSpawner {
                    id: UiNodePath::of_ui_node(spawner),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system
            .table_spawner(&UiNodePath::of_ui_node(spawner))?
            .connect(rows)?;
        for (rule, slot, value) in [
            (1, "speed", Value::Number(NumberValue(0.6))),
            (
                1,
                "speed_variation",
                Value::Normalized(NormalizedValue(0.5)),
            ),
            (2, "strength", Value::Number(NumberValue(1.0))),
            (
                2,
                "direction",
                Value::Direction2D(Direction2DValue(glam::DVec2::new(0.0, -1.0))),
            ),
            (3, "lifetime", Value::Number(NumberValue(0.6))),
            (3, "variation", Value::Normalized(NormalizedValue(0.0))),
        ] {
            system
                .rule_input(
                    &UiNodePath::of_ui_node(NodeId::new(0, rule)),
                    &SlotId::new(slot)?,
                )?
                .connect(graph.add_node(HirConstantDyn::new(value)))?;
        }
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

/// `CSV` parsed into a Table, and its type.
fn rows(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |id: &str, value_type, role: Option<ElementRole>| -> Result<Member> {
        Ok(Member {
            id: SlotId::new(id)?,
            slot_type: match value_type {
                // Colours with alpha, in sRGB as a CSV's are.
                ValueType::Color => SlotType::Leaf(LeafType::list(value_type).with_alpha()),
                _ => SlotType::column_of(value_type),
            },
            role: role.map(Role::Element),
        })
    };
    let table = Table::new(
        vec![
            column("at", ValueType::Vector2, Some(ElementRole::Position))?,
            column("tint", ValueType::Color, Some(ElementRole::Color))?,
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

// The image spans -1 to 1 vertically, and wider horizontally.
const CSV: &str = r"at_x,at_y,tint_r,tint_g,tint_b,tint_a,weight
-1.2,0.5,1,0.3,0.2,1,1
-0.6,-0.2,1,0.8,0.2,1,2
0,0.6,0.3,1,0.3,1,3
0.6,-0.3,0.2,0.6,1,1,4
1.2,0.4,0.8,0.3,1,1,5
";
