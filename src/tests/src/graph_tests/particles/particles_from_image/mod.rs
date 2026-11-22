//! Particles from an image: the pixels of `test_pattern_small.png` (64x36), every other one of
//! every other row (`DtnImagePixels`), a fixed population of 32x18 particles, each at its pixel
//! in its colour, the image spanning the height of the render. The shipped Init Velocity at
//! Random throws each in a direction of its own, Gravity pulls it down. Frame 0 shows the pattern
//! as dots - its grey grid, white border and coloured corners - frame 30 the dots scattered and
//! falling, each still of its pixel's colour. The pixels come in reading order on every run, so
//! each particle draws the same random numbers on both runs.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::{DtnImagePixels, DtyKeepPixelsBy, KeepPixelsBy};
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSprites, DtnParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleRuleInstance, ParticleSources, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_particle_rule;
use runtime::NodeId;
use slots::prelude::*;
use slots::{EnumValueBridge, SlotId};
use std::collections::HashSet;
use std::sync::Arc;

/// The text of the shipped rule file at `path`, in `res/Library/Particles`, without its
/// extension.
macro_rules! shipped {
    ($path:literal) => {
        include_str!(concat!(
            "../../../../../apps/editor/res/Library/Particles/",
            $path,
            ".clbparticlerule"
        ))
    };
}

pub fn test_first_run() -> Result<Box<dyn ErasedDataNode>> {
    particles_from_image()
}

/// The same system again, in the same process: it draws the same image.
pub fn test_second_run() -> Result<Box<dyn ErasedDataNode>> {
    particles_from_image()
}

fn particles_from_image() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let pixels = pixels(&mut graph)?;
    let velocity = rule(1, shipped!("Init/Init Velocity at Random"))?;
    let gravity = rule(2, shipped!("Force/Gravity"))?;
    let radius = rule(3, shipped!("Init/Init Radius"))?;
    let population = NodeId::new(0, 4);
    let particles = {
        let mut system = DtnParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![velocity, gravity, radius],
                populations: vec![ParticlePopulation {
                    id: population,
                    table: DtnImagePixels::table()?,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.population()?.connect(pixels)?;
        for (rule, slot, value) in [
            (1, "speed", Value::Number(NumberValue(0.4))),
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
            (3, "radius", Value::Number(NumberValue(0.04))),
            (3, "variation", Value::Normalized(NormalizedValue(0.0))),
        ] {
            system
                .rule_input(NodeId::new(0, rule), &SlotId::new(slot)?)?
                .connect(graph.add_node(DtnConstantDyn::new(value)))?;
        }
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    let sprites = {
        let mut sprites = DtnParticleSprites::new(particle_table)?;
        sprites.particles.connect(particles)?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// Every other pixel of every other row of the test pattern, as a Table.
fn pixels(graph: &mut DataGraph) -> Result<OutputPin<TypedAtConstruction>> {
    let image = {
        let mut decode = DtnDecodeImage::new();
        decode
            .data
            .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(
                include_bytes!("../../../../test-images/test_pattern_small.png").to_vec(),
            ))));
        graph.add_node(decode)
    };
    let mut pixels = DtnImagePixels::new()?;
    pixels.image.connect(image)?;
    // The default option, Alpha, keeps every opaque pixel. `default_value` carries the
    // option's index, which the shader reads.
    let by_alpha = KeepPixelsBy::default_value().unwrap();
    pixels.keep_by.connect(
        graph
            .add_node(DtnConstantDyn::new(by_alpha))
            .try_typed::<DtyKeepPixelsBy>()?,
    );
    pixels
        .threshold
        .connect(graph.add_node(DtnConstant::new(DtnImagePixels::DEFAULT_THRESHOLD)));
    pixels
        .stride
        .connect(graph.add_node(DtnConstant::new(IntegerValue(2))));
    Ok(graph.add_node(pixels))
}

/// The shipped rule file `text`, placed by the UiNode `counter`.
fn rule(counter: u64, text: &str) -> Result<ParticleRuleInstance> {
    Ok(ParticleRuleInstance {
        id: NodeId::new(0, counter),
        rule: Arc::new(reflect_rule(&read_particle_rule(text)?.source)?),
        undriven: HashSet::new(),
    })
}
