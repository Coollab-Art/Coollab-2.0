//! Wrap, a shipped rule (`res/Library`): ten particles of a Table, each thrown in a
//! direction of its own at the same speed (Init Velocity at Random), kept in a square box in the
//! middle of the image - one leaving it by a side comes back by the opposite one. Frame 60 shows
//! every particle still in the box, a second later: each has travelled further than the box is
//! wide, so without the rule all would have left it.

use slots::{ElementRole, Role};
use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleRuleInstance, ParticleSources, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_particle_rule;
use glam::DVec2;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{Member, SlotId, SlotType, Table, ValueType};
use std::collections::HashSet;
use std::sync::Arc;

/// The text of the shipped rule file at `path`, in `res/Library`, without its
/// extension.
macro_rules! shipped {
    ($path:literal) => {
        include_str!(concat!(
            "../../../../../apps/editor/res/Library/Particle Rules/",
            $path,
            ".clbparticlerule"
        ))
    };
}

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    wrapping()
}

/// The same system again, in the same process: it draws the same image.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    wrapping()
}

fn wrapping() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (points, table) = points(&mut graph)?;
    let velocity = rule(1, shipped!("Init Velocity at Random"))?;
    let wrap = rule(2, shipped!("Wrap"))?;
    let rules = vec![velocity, wrap];
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: rules.clone(),
                populations: vec![ParticlePopulation {
                    id: UiNodePath::of_ui_node(NodeId::new(0, 3)),
                    table,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.population()?.connect(points)?;
        feed_inputs(
            &mut graph,
            &mut system,
            &rules,
            &[
                (1, "speed", number(1.8)),
                (
                    1,
                    "speed_variation",
                    Value::Normalized(NormalizedValue(0.0)),
                ),
                (2, "size", vector(1.4, 1.4)),
            ],
        )?;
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
        rule: Arc::new(reflect_rule(&read_particle_rule(text)?.source)?),
        undriven: HashSet::new(),
        filter: Default::default(),
    })
}

/// Each value input of each rule of `system` fed its value in `values`, by its rule and its
/// slot, else its default.
fn feed_inputs(
    graph: &mut HirGraph,
    system: &mut HirParticleSystem,
    rules: &[ParticleRuleInstance],
    values: &[(u64, &str, Value)],
) -> Result<()> {
    for rule in rules {
        let inputs = rule.rule.inputs(Dimension::Two).unwrap_or_default();
        for input in inputs.iter().filter(|input| !input.contract.compile_time) {
            let slot = &input.contract.id;
            let value = (values.iter())
                .find(|(counter, id, _)| {
                    UiNodePath::of_ui_node(NodeId::new(0, *counter)) == rule.id
                        && *id == slot.as_str()
                })
                .map(|(_, _, value)| value.clone())
                .or_else(|| input.default.clone())
                .expect("a rule's value input has a default");
            system
                .rule_input(&rule.id, slot)?
                .connect(graph.add_node(HirConstantDyn::new(value)))?;
        }
    }
    Ok(())
}

fn number(value: f64) -> Value {
    Value::Number(NumberValue(value))
}

fn vector(x: f64, y: f64) -> Value {
    Value::Vector2(Vector2Value(DVec2::new(x, y)))
}

/// Points parsed from `CSV`, each with its size, and their Table's type.
fn points(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |id: &str, kind| -> Result<Member> {
        Ok(Member {
            id: SlotId::new(id)?,
            slot_type: SlotType::column_of(kind),
            role: ElementRole::named(id).map(Role::Element),
        })
    };
    let table = Table::new(
        vec![
            column("position", ValueType::Vector2)?,
            column("size", ValueType::Vector2)?,
        ],
        vec![],
    )?;
    let mut parse = HirParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(CSV.as_bytes().to_vec()))));
    Ok((graph.add_node(parse), table))
}

const CSV: &str = r"position_x,position_y,size_x,size_y
-0.6,0.3,0.1,0.1
-0.3,0.5,0.1,0.1
0,0.2,0.1,0.1
0.3,0.6,0.1,0.1
0.6,0.4,0.1,0.1
-0.5,-0.2,0.1,0.1
-0.1,-0.4,0.1,0.1
0.2,-0.1,0.1,0.1
0.5,-0.3,0.1,0.1
0.1,0.4,0.1,0.1
";
