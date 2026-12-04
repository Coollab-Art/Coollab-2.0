//! Push by Image: a grid of white particles over `test_pattern_small.png` - every other of its
//! pixels, every other row (`HirImagePixels`) - each pushed by the shipped Push by Image, reading
//! the same pattern, and slowed by Drag. Frame 0 shows the even grid. By frame 60 the particles
//! near the pattern's white circle have run up the brightness onto it, drawing a ring of dots,
//! while those over the flat dark grey, where the brightness does not rise, stay in their grid.
//! With a negative strength (the variant `toward_dark`) they flee the circle instead, leaving an empty
//! ring between the dots crowding inside it and those pushed out. A push reading the image wrong
//! - upside down, squashed - would draw its ring elsewhere.

use crate::Result;
use compiler::hir_graph::*;
use compiler::image::{HirImagePixels, KeepPixelsBy};
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleRuleInstance, ParticleSources, reflect_rule,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use coollab_formats::read_rule_source;
use coollab_formats::shipped_modules;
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
            "../../../../../apps/editor/res/Library/Particles/",
            $path,
            ".clbbrick"
        ))
    };
}

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let strength = graph.add_parameter_with_default::<DtyNumber>(
        "strength",
        Value::Number(NumberValue(1.0)),
        EditingSpec::default(),
    );
    let image = {
        let mut decode = HirDecodeImage::new();
        decode
            .data
            .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(
                include_bytes!("../../../../test-images/test_pattern_small.png").to_vec(),
            ))));
        graph.add_node(decode)
    };
    let grid = grid(&mut graph, image.clone())?;
    let push = rule(1, shipped!("Push by Image"))?;
    let drag = rule(2, shipped!("Drag"))?;
    let color = rule(3, shipped!("Init Color"))?;
    let size = rule(4, shipped!("Init Size"))?;
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![push, drag, color, size],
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
            (4, "size", Value::Number(NumberValue(0.04))),
            (4, "variation", Value::Normalized(NormalizedValue(0.0))),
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

/// Every other pixel of every other row of `image`, whatever its colour: an even grid over it.
fn grid(
    graph: &mut HirGraph,
    image: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<TypedAtConstruction>> {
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
