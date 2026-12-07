//! Particle Collision, a shipped rule (`res/Library`): 120 disks of a Table, in rows above a
//! box, falling (Gravity) into it (Bounce in Bounds, which keeps them in) and piling up at its
//! bottom instead of passing through each other, their constraints run four times a step, as the
//! rule asks. Their sizes differ, so the pile is uneven. Frame 45 shows them falling, the bottom
//! rows landed. The second run draws the same images: the constraints' grid orders every cell's
//! particles the same on every run, so every sum over neighbours is the same. How the pile
//! settles is `pile_settles`'s to check: past the first landings, the float precision of each
//! GPU sends every particle somewhere else, in a pile of the same shape.
//!
//! The other piles are this one with one thing changed ([`Pile`]).

use crate::graph_tests::particles::{draw, feed_inputs, number, read_back, rule_instance};
use crate::graph_tests::particles::{ui_node_path, vector};
use crate::particle_properties::Particles;
use crate::run_tests::CheckRun;
use crate::{Result, verify};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSystem, MinRateFrom, ParticlePopulation, ParticleRule,
    ParticleRuleInstance, ParticleShape, ParticleSources, RoleOptions,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use coollab_formats::{read_rule_source, shipped_modules};
use runtime::Counter;
use slots::prelude::*;
use slots::{Member, SlotId, SlotType, Table, ValueType};
use std::fmt::Write;
use std::sync::Arc;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(&PILE)
}

/// The same scene again, in the same process: it draws the same images.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(&PILE)
}

/// What sets a pile apart from another.
pub(crate) struct Pile {
    pub(crate) shape: ParticleShape,
    /// Bounce in Bounds' bounciness, its default when `None`.
    pub(crate) bounciness: Option<f64>,
    /// Particle Collision's constraints run once a step, rather than the four times it asks.
    pub(crate) collision_once_a_step: bool,
}

/// Disks, on a floor that does not bounce.
pub(crate) const PILE: Pile = Pile {
    shape: ParticleShape::Disk,
    bounciness: Some(0.0),
    collision_once_a_step: false,
};

/// The box's size, centred on the origin, which keeps the particles' centres in.
pub(crate) const BOX_SIZE: (f64, f64) = (2.4, 1.8);

/// The pile drawn, each particle as its shape.
pub(crate) fn drawn(pile: &Pile) -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (particles, table) = particles(&mut graph, pile)?;
    let drawn = draw(&mut graph, particles, table, pile.shape)?;
    graph.set_output(drawn);
    Ok(Box::new(graph))
}

/// The pile's particle Table, read back (`read_back`) for a check to assert on.
pub(crate) fn read_back_particles(pile: &Pile) -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let (particles, table) = particles(&mut graph, pile)?;
    let read = read_back(&mut graph, particles, &table)?;
    graph.set_output(read);
    Ok(Box::new(graph))
}

/// What a settled pile's check allows: what NVIDIA and WARP measured, with a margin.
pub(crate) struct Settled {
    /// How deep two particles overlap at most, as a fraction of the smaller one's size.
    pub(crate) overlap: f64,
    /// The particles' mean height, from and to.
    pub(crate) height: (f64, f64),
    /// How far a particle moves at most in a frame.
    pub(crate) moved: f64,
}

/// The pile four seconds along, frame 240: all of its particles in the box, settled - moving
/// less than `settled.moved` in a frame - piled up rather than passing through each other, as
/// high as `settled.height` says. Each step builds the grid of the constraints on the positions
/// the integration predicted, and every pass of the constraints writes the attributes in place:
/// none of them copied.
pub(crate) fn verify_settled(run: &mut CheckRun, pile: &Pile, settled: &Settled) -> Result<()> {
    let before = Particles::of(&run.advance_to(239)?)?;
    let particles = Particles::of(&run.advance_to(240)?)?;
    let copies = run.counted()?.get(Counter::BufferCopies);
    verify!(copies == 0, "{copies} buffer copies, expected none");
    particles.count_between(120, 120)?;
    particles.all_inside(BOX_SIZE)?;
    particles.overlap_at_most(pile.shape, settled.overlap)?;
    particles.mean_height_between(settled.height.0, settled.height.1)?;
    particles.moved_at_most(&before, settled.moved)
}

/// The system's particle Table, and its type.
fn particles(graph: &mut HirGraph, pile: &Pile) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let (points, table) = points(graph)?;
    let collision = {
        let mut source = read_rule_source(shipped!("Particle Collision"), &shipped_modules())?;
        if pile.collision_once_a_step {
            for output in &mut source.outputs {
                if let RoleOptions::Constraint { options, .. } = &mut output.options {
                    options.iterations = None;
                }
            }
        }
        Arc::new(ParticleRule::new(source)?)
    };
    let rules = vec![
        rule_instance(1, shipped!("Gravity"))?,
        rule_instance(2, shipped!("Bounce in Bounds"))?,
        ParticleRuleInstance::new(ui_node_path(3), collision, Dimension::Two)?,
    ];
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            shape: pile.shape,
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
    let mut values = vec![
        (1, "strength", number(3.0)),
        (2, "size", vector(BOX_SIZE.0, BOX_SIZE.1)),
    ];
    if let Some(bounciness) = pile.bounciness {
        values.push((
            2,
            "bounciness",
            Value::Percentage(PercentageValue(bounciness)),
        ));
    }
    feed_inputs(graph, &mut system, &rules, &values)?;
    let particle_table = system.output_table().clone();
    let particles = graph.add_node(system).output_pin_named("particles")?;
    Ok((particles, particle_table))
}

/// 120 particles in 10 rows of 12 over the box's upper half, each moved off its lattice point by
/// a fixed amount of its own, of sizes from 0.08 to 0.14, and their Table's type.
fn points(graph: &mut HirGraph) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let column = |id: &str, value_type| -> Result<Member> {
        Ok(Member::deducing_role(
            SlotId::new(id)?,
            SlotType::column_of(value_type),
        ))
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
