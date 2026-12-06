//! Constrain to an SDF: a grid of white particles over the image - every other pixel of
//! `test_pattern_small.png`, every other row (`HirImagePixels`) - kept inside a disk of radius 0.6
//! at the centre by the shipped Constrain to an SDF, the disk composed into the update kernel, and
//! falling under Gravity. Frame 0 shows the first step: the particles that were outside the disk
//! already put on its edge, drawing its outline around the grid inside. By frame 60 the whole
//! population has fallen, the outline flattened onto the disk's lower edge and the grid inside
//! moved down - particles below the disk, or outside it anywhere, would show the constraint read
//! the shape wrong; a grid left out of the disk, the shape not read at all.

use crate::Result;
use crate::graph_tests::particles::rule_instance;
use compiler::CodeEnvironment;
use compiler::hir_graph::*;
use compiler::image::{HirImagePixels, KeepPixelsBy};
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleSources,
};
use compiler::particles::{ParticleShape, add_particle_shape_drawing};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{Encoding, FloatWidth, Form, SlotId};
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

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let grid = grid(&mut graph)?;
    let disk = disk(&mut graph)?;
    let constrain = rule_instance(1, shipped!("Constrain to an SDF"))?;
    let gravity = rule_instance(2, shipped!("Gravity"))?;
    let color = rule_instance(3, shipped!("Init Color"))?;
    let size = rule_instance(4, shipped!("Init Size"))?;
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![constrain, gravity, color, size],
                populations: vec![ParticlePopulation {
                    id: UiNodePath::of_ui_node(NodeId::new(0, 5)),
                    table: HirImagePixels::table()?,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.population()?.connect(grid)?;
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 1)),
                &SlotId::new("shape")?,
            )?
            .connect(disk)?;
        for (rule, slot, value) in [
            (1, "keep_inside", Value::Bool(BoolValue(true))),
            (3, "color", Value::Color(ColorValue::WHITE)),
            (4, "size", Value::Number(NumberValue(0.04))),
            (4, "variation", Value::Percentage(PercentageValue(0.0))),
        ] {
            system
                .rule_input(
                    &UiNodePath::of_ui_node(NodeId::new(0, rule)),
                    &SlotId::new(slot)?,
                )?
                .connect(graph.add_node(HirConstantDyn::new(value)))?;
        }
        plug_unwired_value_inputs_with_constants(&mut graph, &mut system)?;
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

/// A disk of radius 0.6 at the centre, as a shape.
fn disk(graph: &mut HirGraph) -> Result<OutputPin<TypedAtConstruction>> {
    let disk = HirValueFunction::new(
        "fn main(position: vec2f) -> f32 { return length(position) - 0.6; }",
        "main",
        ValueFunctionType {
            encoding: Encoding::SignedDistance(FloatWidth::F32),
            form: Form::IMAGE,
        },
        Vec::new(),
        CodeEnvironment::none(),
    )?;
    Ok(graph.add_node(disk))
}

/// Every other pixel of every other row of `test_pattern_small.png`, whatever its colour: an
/// even grid over it.
fn grid(graph: &mut HirGraph) -> Result<OutputPin<TypedAtConstruction>> {
    let image = {
        let mut decode = HirDecodeImage::new();
        decode
            .data
            .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(
                include_bytes!("../../../../test-images/test_pattern_small.png").to_vec(),
            ))));
        graph.add_node(decode)
    };
    let mut pixels = HirImagePixels::new()?;
    pixels.image.connect(image)?;
    pixels
        .keep_by
        .connect(graph.add_node(HirConstant::new(KeepPixelsBy::All)));
    pixels
        .threshold
        .connect(graph.add_node(HirConstant::new(HirImagePixels::DEFAULT_THRESHOLD)));
    pixels
        .stride
        .connect(graph.add_node(HirConstant::new(IntegerValue(2))));
    Ok(graph.add_node(pixels))
}
