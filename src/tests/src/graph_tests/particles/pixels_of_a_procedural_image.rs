//! The pixels of a procedural image (`HirImagePixels`) - an orange disk of radius 0.6, a function
//! of a position - baked straight at the resolution its `resolution` input gives, 16x16, never at
//! the render size: a 16x16 grid of the scene frame, each pixel inside the disk an orange dot drawn
//! by the Sprites, the transparent ones outside it kept out. Dots spaced by the render's pixels
//! instead would show the bake taken at the render size.

use crate::Result;
use compiler::CodeEnvironment;
use compiler::hir_graph::*;
use compiler::image::{HirImagePixels, KeepPixelsBy};
use compiler::ir::*;
use compiler::particles::{HirParticleSprites, ParticleShape, add_shape_drawing};
use compiler::plug_unwired_value_inputs_with_constants;
use slots::prelude::*;
use slots::{AlphaEncoding, Encoding, Form};
use utils::ImageSize;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let disk = graph.add_node(HirValueFunction::new(
        "fn main(position: vec2f) -> vec4f { return select(vec4f(0.0), vec4f(1.0, 0.5, 0.0, 1.0), length(position) < 0.6); }",
        "main",
        ValueFunctionType {
            encoding: Encoding::linear_color(AlphaEncoding::Premultiplied),
            form: Form::IMAGE,
        },
        Vec::new(),
        CodeEnvironment::none(),
    )?);
    let pixels = {
        let mut pixels = HirImagePixels::new()?;
        pixels.image.connect(disk)?;
        pixels
            .keep_by
            .connect(graph.add_node(HirConstant::new(KeepPixelsBy::Alpha)));
        pixels
            .threshold
            .connect(graph.add_node(HirConstant::new(NumberValue(0.5))));
        pixels
            .stride
            .connect(graph.add_node(HirConstant::new(HirImagePixels::DEFAULT_STRIDE)));
        pixels
            .resolution
            .connect(graph.add_node(HirConstant::new(ImageSizeValue(ImageSize::new(16, 16)?))));
        graph.add_node(pixels)
    };
    let sprites = {
        let mut sprites = HirParticleSprites::new(HirImagePixels::table()?)?;
        sprites.particles.connect(pixels)?;
        sprites
            .sprite
            .connect(add_shape_drawing(&mut graph, ParticleShape::Disk)?)?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}
