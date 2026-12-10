//! A ball dropped from 1.4 above the floor of a Bounce in Bounds at 80% bounciness, under Gravity:
//! it keeps 80% of its speed as it bounces, so it rises back to 64% of the height it fell from.
//! The bounce is on the velocity the step derived from where the floor kept the ball, so a
//! velocity counting the floor's push too would throw it higher.

use super::{BOX_SIZE, number, percentage, read_back_particles, rule_instance, set_rule_inputs, ui_node_path, vector};
use crate::particle_properties::Particles;
use crate::run_tests::CheckRun;
use crate::{Result, verify};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSystem, MinRateFrom, ParticlePopulation, ParticleShape,
    ParticleSources,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use slots::{Member, SlotId, SlotType, Table, ValueType};
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    read_back_particles(|graph| falling_ball(graph, 0.8))
}

pub fn check(run: &mut CheckRun) -> Result<()> {
    let heights = heights_until(run, 200)?;
    let landing = first_landing(&heights)?;
    let floor = -0.5 * BOX_SIZE.1;
    // Until it lands again, a fall from its apex as long as the rise to it.
    let apex = (heights[landing..].iter()).copied().fold(f64::MIN, f64::max);
    let kept = (apex - floor) / (DROPPED_FROM - floor);
    // 0.8 squared: 0.64, less what a step's length loses at the floor.
    verify!(
        (0.55..=0.72).contains(&kept),
        "the ball rose back to {kept:.3} of the height it fell from, expected about 0.64"
    );
    Ok(())
}

/// Where the ball starts, above the floor of the box.
pub(crate) const DROPPED_FROM: f64 = 0.5;

/// The ball's height on each frame from 0 to `last`.
pub(crate) fn heights_until(run: &mut CheckRun, last: u32) -> Result<Vec<f64>> {
    (0..=last)
        .map(|frame| {
            let particles = Particles::of(&run.advance_to(frame)?)?;
            let [ball] = particles.0.as_slice() else {
                return Err(utils::internal_error!("{} balls, expected one", particles.0.len()));
            };
            Ok(ball.position.y)
        })
        .collect()
}

/// The frame the ball stops falling on, at the floor: the last before it bounces, or the first
/// it rests on.
pub(crate) fn first_landing(heights: &[f64]) -> Result<usize> {
    let floor = -0.5 * BOX_SIZE.1;
    let landing = (heights.windows(2)).position(|pair| pair[1] >= pair[0]);
    // Within a frame's fall of the floor: 0.07 when it lands.
    let landed = landing.filter(|frame| heights[*frame] <= floor + 0.1);
    verify!(
        landed.is_some(),
        "the ball stopped falling at {:?}, not at the floor, at {floor}",
        landing.map(|frame| heights[frame])
    );
    Ok(landed.unwrap_or_default())
}

/// One ball in the box of the piles, falling under Gravity onto the floor of a Bounce in Bounds of
/// `bounciness`; its system's particle Table, and its type.
pub(crate) fn falling_ball(
    graph: &mut HirGraph,
    bounciness: f64,
) -> Result<(OutputPin<TypedAtConstruction>, Table)> {
    let table = Table::new(
        vec![
            Member::deducing_role(SlotId::new("position")?, SlotType::column_of(ValueType::Vector2)),
            Member::deducing_role(SlotId::new("size")?, SlotType::column_of(ValueType::Vector2)),
        ],
        vec![],
    )?;
    let csv = format!("position_x,position_y,size_x,size_y\n0,{DROPPED_FROM},0.1,0.1\n");
    let mut parse = HirParseCsv::new(table.clone())?;
    parse
        .bytes
        .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(csv.into_bytes()))));
    let ball = graph.add_node(parse);
    let rules = vec![
        rule_instance(1, shipped!("Gravity"))?,
        rule_instance(2, shipped!("Bounce in Bounds"))?,
    ];
    let mut system = HirParticleSystem::new(
        Dimension::Two,
        ParticleSources {
            shape: ParticleShape::Disk,
            rules: rules.clone(),
            populations: vec![ParticlePopulation {
                id: ui_node_path(3),
                table,
            }],
            ..ParticleSources::default()
        },
        MinRateFrom::Rules,
    )?;
    system.population()?.connect(ball)?;
    set_rule_inputs(
        graph,
        &mut system,
        vec![
            (1, "strength", number(3.0)),
            (2, "size", vector(BOX_SIZE.0, BOX_SIZE.1)),
            (2, "bounciness", percentage(bounciness)),
        ],
    )?;
    plug_unwired_value_inputs_with_constants(graph, &mut system)?;
    let particle_table = system.output_table().clone();
    let particles = graph.add_node(system).output_pin_named("particles")?;
    Ok((particles, particle_table))
}
