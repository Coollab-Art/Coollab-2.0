//! Push by Image near the frame's edge: a grid of white particles over the whole render - every
//! other pixel of `test_pattern_small.png`, every other row (`HirImagePixels`) - each pushed by the
//! shipped Push by Image up a brightness rising evenly from left to right, and slowed by Drag. The
//! brightness is a procedural function calling `fwidth`, so it is baked into an image before a
//! kernel reads it, over the frame grown by the rule's reach (`bounds: {dilate: "{reach}"}`).
//! Frame 0 shows the even grid. By frame 30 every particle has moved right by the same distance,
//! the grid whole, a band emptied on the left: the image a particle near an edge reads on its
//! outer side is the same ramp. Baked over the frame alone, it would read nothing past the right
//! edge, where the brightness falls to nothing, and the last columns would turn back left, piling
//! up against the others.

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
use compiler::particles::{ParticleShape, add_shape_drawing};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{AlphaEncoding, Encoding, Form, SlotId};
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
    let ramp = ramp(&mut graph)?;
    let push = rule_instance(1, shipped!("Push by Image"))?;
    let drag = rule_instance(2, shipped!("Drag"))?;
    let color = rule_instance(3, shipped!("Init Color"))?;
    let size = rule_instance(4, shipped!("Init Size"))?;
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
            .connect(ramp)?;
        for (rule, slot, value) in [
            (1, "strength", Value::Number(NumberValue(10.0))),
            (1, "reach", Value::Number(NumberValue(0.2))),
            (2, "amount", Value::Number(NumberValue(3.0))),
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
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    let sprites = {
        let mut sprites = HirParticleSprites::new(particle_table)?;
        sprites.particles.connect(particles)?;
        sprites
            .sprite
            .connect(add_shape_drawing(&mut graph, ParticleShape::Disk)?)?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// A grey rising evenly from left to right, opaque, by a fifth per unit: a fragment stage's
/// function, which calls `fwidth` - to nothing - so only a bake gives it to a kernel.
fn ramp(graph: &mut HirGraph) -> Result<OutputPin<TypedAtConstruction>> {
    let ramp = HirValueFunction::new(
        r"
fn main(position: vec2f) -> vec4f {
    let grey = 0.5 + 0.2 * position.x + 0.0 * fwidth(position.x);
    return vec4f(vec3f(grey), 1.0);
}
",
        "main",
        ValueFunctionType {
            encoding: Encoding::linear_color(AlphaEncoding::Premultiplied),
            form: Form::IMAGE,
        },
        Vec::new(),
        CodeEnvironment::none(),
    )?;
    Ok(graph.add_node(ramp))
}

/// Every other pixel of every other row of `test_pattern_small.png`, whatever its colour: an
/// even grid over the render.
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
