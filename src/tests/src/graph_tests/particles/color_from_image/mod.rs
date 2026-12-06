//! Colour from an image: the shipped Spawn at Rate and Init Position in Box scatter particles
//! over the whole of `test_pattern_small.png`, Init Velocity at Random sets each drifting, and the
//! shipped Color from Image colours each, at every step, as the pattern is where it stands - the
//! image spanning the height of the render, centred, as wide as its aspect ratio (its sides past
//! the render's). Frame 30 shows the pattern stippled by a thousand and a half dots, the right
//! way up: red in its top left corner, green in its top right, blue and yellow at the bottom, the
//! white circle and the hue gradient through the middle, the grey grid. Unsampled, every dot would
//! be white; a pattern upside down or squashed would show the image function placing it wrong.

use crate::Result;
use crate::graph_tests::particles::rule_instance;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticleSources,
};
use compiler::particles::{ParticleShape, add_particle_shape_drawing};
use compiler::plug_unwired_value_inputs_with_constants;
use glam::DVec2;
use runtime::{NodeId, UiNodePath};
use slots::SlotId;
use slots::prelude::*;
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
    color_from_image()
}

/// The same system again, in the same process: it draws the same image.
pub fn test_second_run() -> Result<Box<dyn ErasedHirNode>> {
    color_from_image()
}

fn color_from_image() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let image = {
        let mut decode = HirDecodeImage::new();
        decode
            .data
            .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(
                include_bytes!("../../../../test-images/test_pattern_small.png").to_vec(),
            ))));
        graph.add_node(decode)
    };
    let spawn = rule_instance(1, shipped!("Spawn at Rate"))?;
    let color = rule_instance(2, shipped!("Color from Image"))?;
    let size = rule_instance(3, shipped!("Init Size"))?;
    let position = rule_instance(4, shipped!("Init Position in Box"))?;
    let velocity = rule_instance(5, shipped!("Init Velocity at Random"))?;
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![spawn, color, size, position, velocity],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 2)),
                &SlotId::new("image")?,
            )?
            .connect(image)?;
        for (rule, slot, value) in [
            (1, "rate", Value::Number(NumberValue(3000.0))),
            (3, "size", Value::Number(NumberValue(0.05))),
            (3, "variation", Value::Percentage(PercentageValue(0.0))),
            (4, "center", Value::Vector2(Vector2Value(DVec2::ZERO))),
            // The pattern's whole extent: 16:9, 2 units tall.
            (
                4,
                "size",
                Value::Vector2(Vector2Value(DVec2::new(3.56, 2.0))),
            ),
            (5, "speed", Value::Number(NumberValue(0.2))),
            (
                5,
                "speed_variation",
                Value::Percentage(PercentageValue(0.5)),
            ),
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
        sprites
            .sprite
            .connect(add_particle_shape_drawing(&mut graph, ParticleShape::Disk)?)?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}
