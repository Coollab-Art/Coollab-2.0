//! Particle Collision, a shipped rule (`res/Library`): [`PARTICLE_COUNT`] disks of a Table, in
//! rows above a box, falling (Gravity) into it (Bounce in Bounds, which keeps them in) and piling
//! up at its bottom instead of passing through each other, their constraints run four times a
//! step, as the rule asks. Their sizes differ, so the pile is uneven. Frame 45 shows them falling, the bottom
//! rows landed. The second run draws the same images: the constraints' grid orders every cell's
//! particles the same on every run, so every sum over neighbours is the same. How the pile
//! settles is `pile_settles`'s to check: past the first landings, the float precision of each
//! GPU sends every particle somewhere else, in a pile of the same shape.
//!
//! The other piles are this one with one thing changed ([`Pile`]).

use crate::graph_tests::particles::{
    BOX_SIZE, drawn, number, percentage, rule_instance, set_rule_inputs, ui_node_path, vector,
};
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
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::{read_rule_source, shipped_modules};
use runtime::Counter;
use slots::{Member, SlotId, SlotType, Table, ValueType};
use std::fmt::Write;
use std::sync::Arc;

pub fn test_first_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(PILE.shape, |graph| particles(graph, &PILE))
}

/// The same scene again, in the same process: it draws the same images.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    drawn(PILE.shape, |graph| particles(graph, &PILE))
}

/// What sets a pile apart from another.
pub(crate) struct Pile {
    pub(crate) shape: ParticleShape,
    /// Bounce in Bounds' bounciness, its default when `None`.
    pub(crate) bounciness: Option<f64>,
    pub(crate) collision_passes: CollisionPasses,
}

/// How many times a step Particle Collision's constraints run.
pub(crate) enum CollisionPasses {
    /// Four, as the rule asks.
    AsTheRuleAsks,
    OnceAStep,
}

/// Disks, on a floor that does not bounce.
pub(crate) const PILE: Pile = Pile {
    shape: ParticleShape::Disk,
    bounciness: Some(0.0),
    collision_passes: CollisionPasses::AsTheRuleAsks,
};

/// What a settled pile's check allows: what NVIDIA and WARP measured, with a margin.
pub(crate) struct SettledBounds {
    /// How deep two particles overlap at most, as a fraction of the smaller one's size.
    pub(crate) max_overlap_fraction: f64,
    /// The particles' mean height, from and to.
    pub(crate) mean_height_range: (f64, f64),
    /// How far a particle moves at most in a frame.
    pub(crate) max_distance_per_frame: f64,
}

/// The pile on frame 240, four seconds along, against frame 239: all of its particles in the
/// box, within `bounds`.
pub(crate) fn verify_settled(
    run: &mut CheckRun,
    shape: ParticleShape,
    bounds: &SettledBounds,
) -> Result<()> {
    let before = Particles::of(&run.advance_to(239)?)?;
    let particles = Particles::of(&run.advance_to(240)?)?;
    // Each step builds the grid of the constraints on the positions the integration predicted,
    // and every pass of the constraints writes the attributes in place: none of them copied.
    let copies = run.counted()?.get(Counter::BufferCopies);
    verify!(copies == 0, "{copies} buffer copies, expected none");
    particles.verify_count_between(PARTICLE_COUNT, PARTICLE_COUNT)?;
    particles.verify_all_inside(BOX_SIZE)?;
    particles.verify_overlap_at_most(shape, bounds.max_overlap_fraction)?;
    let (low, high) = bounds.mean_height_range;
    particles.verify_mean_height_between(low, high)?;
    particles.verify_moved_at_most(&before, bounds.max_distance_per_frame)?;
    // One step a frame at 60 frames a second, so the velocity the step derived is the frame's
    // motion, a particle against a wall's included.
    particles.verify_velocity_is_motion(&before, 1.0 / 60.0, 0.01)
}

/// The system's particle Table, and its type.
pub(crate) fn particles(
    graph: &mut HirGraph,
    pile: &Pile,
) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let (points, table) = points(graph)?;
    let collision = {
        let mut source = read_rule_source(shipped!("Particle Collision"), &shipped_modules())?;
        match pile.collision_passes {
            CollisionPasses::AsTheRuleAsks => {}
            CollisionPasses::OnceAStep => {
                for output in &mut source.outputs {
                    if let RoleOptions::Constraint { options, .. } = &mut output.options {
                        options.iterations = None;
                    }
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
        values.push((2, "bounciness", percentage(bounciness)));
    }
    set_rule_inputs(graph, &mut system, values)?;
    plug_unwired_value_inputs_with_constants(graph, &mut system)?;
    let particle_table = system.output_table().clone();
    let particles = graph.add_node(system).output_pin_named("particles")?;
    Ok((particles, particle_table))
}

const ROWS: i32 = 10;
const COLUMNS: i32 = 12;
const PARTICLE_COUNT: usize = ROWS as usize * COLUMNS as usize;

/// [`PARTICLE_COUNT`] particles in [`ROWS`] rows of [`COLUMNS`] over the box's upper half, each
/// moved off its lattice point by a fixed amount of its own, of sizes from 0.08 to 0.14, and their
/// Table's type.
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
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            // A wobble of a few hundredths, the same on every run.
            let wobble = |seed: i32| f64::from((row * 7 + column * 13 + seed) % 11 - 5) * 0.006;
            let x = -1.0 + 2.0 * f64::from(column) / f64::from(COLUMNS - 1) + wobble(0);
            let y = -0.1 + 0.95 * f64::from(row) / f64::from(ROWS - 1) + wobble(3);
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
