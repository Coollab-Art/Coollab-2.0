//! Particle Collision, a shipped rule (`res/Library`): 120 disks of a Table, in rows above a
//! box, falling (Gravity) into it (Bounce in Bounds, which keeps them in) and piling up at its
//! bottom instead of passing through each other, their constraints run four times a step, as the
//! rule asks. Their sizes differ, so the pile is uneven. Frame 45 shows them falling, the bottom
//! rows landed, frame 240 the pile settled, holding its height: compare `pile_in_one_pass`. The
//! second run draws the same images: the constraints' grid orders every cell's particles the same
//! on every run, so every sum over neighbours is the same.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleRuleInstance, ParticleShape, ParticleSources, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_particle_rule;
use glam::DVec2;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{ElementRole, Role};
use slots::{Member, SlotId, SlotType, Table, ValueType};
use std::collections::HashSet;
use std::fmt::Write;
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
    pile()
}

/// The same scene again, in the same process: it draws the same images.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    pile()
}

fn pile() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (points, table) = points(&mut graph)?;
    let rules = vec![
        rule(1, shipped!("Gravity"))?,
        rule(2, shipped!("Bounce in Bounds"))?,
        rule(3, shipped!("Particle Collision"))?,
    ];
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                shape: ParticleShape::Disk,
                rules: rules.clone(),
                populations: vec![ParticlePopulation {
                    id: ui_node_path(4),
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
                (1, "strength", number(3.0)),
                (2, "size", vector(2.4, 1.8)),
                (2, "bounciness", Value::Normalized(NormalizedValue(0.0))),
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

fn ui_node_path(counter: u64) -> UiNodePath {
    UiNodePath::of_ui_node(NodeId::new(0, counter))
}

/// The shipped rule file `text`, placed by the UiNode `counter`.
fn rule(counter: u64, text: &str) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: ui_node_path(counter),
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
                .find(|(counter, id, _)| ui_node_path(*counter) == rule.id && *id == slot.as_str())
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

/// 120 particles in 10 rows of 12 over the box's upper half, each moved off its lattice point by
/// a fixed amount of its own, of sizes from 0.08 to 0.14, and their Table's type.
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
    let mut csv = String::from("position_x,position_y,size_x,size_y\n");
    for row in 0..10 {
        for column in 0..12 {
            // A wobble of a few hundredths, the same on every run.
            let wobble = |seed: i32| f64::from((row * 7 + column * 13 + seed) % 11 - 5) * 0.006;
            let x = -1.0 + 2.0 * f64::from(column) / 11.0 + wobble(0);
            let y = -0.1 + 0.95 * f64::from(row) / 9.0 + wobble(3);
            let side = 0.08 + 0.015 * f64::from((row * 3 + column * 5) % 5);
            writeln!(csv, "{x:.4},{y:.4},{side:.4},{side:.4}").expect("writing to a String");
        }
    }
    let mut parse = HirParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(csv.into_bytes()))));
    Ok((graph.add_node(parse), table))
}
