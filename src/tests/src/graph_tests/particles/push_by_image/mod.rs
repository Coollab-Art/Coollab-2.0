//! Push by Image: a grid of white particles over `test_pattern_small.png` - every other of its
//! pixels, every other row (`DtnImagePixels`) - each pushed by the shipped Push by Image, reading
//! the same pattern, and slowed by Drag. Frame 0 shows the even grid. By frame 60 the particles
//! near the pattern's white circle have run up the brightness onto it, drawing a ring of dots,
//! while those over the flat dark grey, where the brightness does not rise, stay in their grid.
//! With a negative strength (the variant `toward_dark`) they flee the circle instead, leaving an empty
//! ring between the dots crowding inside it and those pushed out. A push reading the image wrong
//! - upside down, squashed - would draw its ring elsewhere.

use crate::Result;
use compiler::data_graph::*;
use compiler::image::{DtnImagePixels, KeepPixelsBy};
use compiler::ir::*;
use compiler::particles::{
    Dimension, DtnParticleSprites, DtnParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleRuleInstance, ParticleSources, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_particle_rule;
use runtime::operations::prelude::DtyNumber;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{EditingSpec, SlotId};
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

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let strength = graph.add_parameter_with_default::<DtyNumber>(
        "strength",
        Value::Number(NumberValue(1.0)),
        EditingSpec::default(),
    );
    let image = {
        let mut decode = DtnDecodeImage::new();
        decode
            .data
            .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(
                include_bytes!("../../../../test-images/test_pattern_small.png").to_vec(),
            ))));
        graph.add_node(decode)
    };
    let grid = grid(&mut graph, image.clone())?;
    let push = rule(1, shipped!("Push by Image"))?;
    let drag = rule(2, shipped!("Drag"))?;
    let color = rule(3, shipped!("Init Color"))?;
    let radius = rule(4, shipped!("Init Radius"))?;
    let particles = {
        let mut system = DtnParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![push, drag, color, radius],
                populations: vec![ParticlePopulation {
                    id: UiNodePath::of_ui_node(NodeId::new(0, 5)),
                    table: DtnImagePixels::table()?,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.population()?.connect(grid)?;
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 1)),
                &SlotId::new("image")?,
            )?
            .connect(image)?;
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 1)),
                &SlotId::new("strength")?,
            )?
            .connect(strength)?;
        for (rule, slot, value) in [
            (1, "reach", Value::Number(NumberValue(0.05))),
            (2, "amount", Value::Number(NumberValue(3.0))),
            (
                3,
                "color",
                Value::Color(ColorValue::new(1.0, 1.0, 1.0, 1.0)),
            ),
            (4, "radius", Value::Number(NumberValue(0.02))),
            (4, "variation", Value::Normalized(NormalizedValue(0.0))),
        ] {
            system
                .rule_input(
                    &UiNodePath::of_ui_node(NodeId::new(0, rule)),
                    &SlotId::new(slot)?,
                )?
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

/// Every other pixel of every other row of `image`, whatever its colour: an even grid over it.
fn grid(
    graph: &mut DataGraph,
    image: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut pixels = DtnImagePixels::new()?;
    pixels.image.connect(image)?;
    pixels
        .keep_by
        .connect(graph.add_node(DtnConstant::new(KeepPixelsBy::All)));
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
        id: UiNodePath::of_ui_node(NodeId::new(0, counter)),
        rule: Arc::new(reflect_rule(&read_particle_rule(text)?.source)?),
        undriven: HashSet::new(),
        filter: Default::default(),
    })
}
