//! Eight million particles pushed by the shipped Push by Image, reading `test_pattern_small.png`
//! four times per particle each step through a filtering function: by hand (four loads per read,
//! the same values on every GPU) or by a hardware sampler (one fetch). What the benchmark times is
//! the difference between the two. The particles start on every pixel of a white image of 4000 by
//! 2000 pixels - its Table of colours just within the 128 MiB a software GPU binds at once -,
//! drawn tiny over a small render: the image shows them after their first step, a
//! white field, both filters giving the same one.

use crate::Result;
use crate::graph_tests::particles::{
    draw, percentage, rule_instance, set_rule_inputs, ui_node_path,
};
use compiler::gpu_helpers::{
    HirFullscreenPass, HirInitialColorAttachment, ImageFilter, TextureReads,
};
use compiler::hir_graph::*;
use compiler::image::{HirImagePixels, KeepPixelsBy};
use compiler::ir::*;
use compiler::particles::ParticleShape;
use compiler::particles::{
    Dimension, HirParticleSystem, MinRateFrom, ParticlePopulation, ParticleSources,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use slots::prelude::*;
use slots::{SlotId, Stored};
use std::sync::Arc;
use utils::ImageSize;

pub fn test_filtered_by_hand() -> Result<Box<dyn ErasedHirNode>> {
    pushed(ImageFilter::ByHand)
}

pub fn test_filtered_by_hardware() -> Result<Box<dyn ErasedHirNode>> {
    pushed(ImageFilter::Hardware)
}

fn pushed(image_filter: ImageFilter) -> Result<Box<dyn ErasedHirNode>> {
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
    let field = {
        let mut pixels = HirImagePixels::new()?;
        pixels.image.connect(white_image(&mut graph)?)?;
        pixels
            .keep_by
            .connect(graph.add_node(HirConstant::new(KeepPixelsBy::All)));
        pixels
            .threshold
            .connect(graph.add_node(HirConstant::new(HirImagePixels::DEFAULT_THRESHOLD)));
        pixels
            .stride
            .connect(graph.add_node(HirConstant::new(IntegerValue(1))));
        graph.add_node(pixels)
    };
    let push = rule_instance(1, shipped!("Push by Image"))?;
    let color = rule_instance(2, shipped!("Init Color"))?;
    let size = rule_instance(3, shipped!("Init Size"))?;
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![push, color, size],
                populations: vec![ParticlePopulation {
                    id: ui_node_path(4),
                    table: HirImagePixels::table()?,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.image_filter = image_filter;
        system.population()?.connect(field)?;
        system
            .rule_input(&ui_node_path(1), &SlotId::new("image")?)?
            .connect(image)?;
        set_rule_inputs(
            &mut graph,
            &mut system,
            [
                (2, "color", Value::Color(ColorValue::WHITE)),
                (3, "size", Value::Length(LengthValue(0.001))),
                (3, "variation", percentage(0.0)),
            ],
        )?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut system)?;
        system
    };
    let particle_table = particles.output_table().clone();
    let particles = graph.add_node(particles).output_pin_named("particles")?;
    let sprites = draw(&mut graph, particles, particle_table, ParticleShape::Disk)?;
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// A white image of 4000 by 2000 pixels: one particle on each.
fn white_image(graph: &mut HirGraph) -> Result<OutputPin<TypedAtConstruction>> {
    let attachment = {
        let mut attachment = HirInitialColorAttachment::new(Stored::SRGB_U8_STRAIGHT);
        attachment.size.connect(
            graph.add_node(HirConstant::new(ImageSizeValue(ImageSize::new(
                4000, 2000,
            )?))),
        );
        attachment
            .clear_color
            .connect(graph.add_node(HirConstant::new(ColorValue::BLACK)));
        graph.add_node(attachment)
    };
    let mut pass =
        HirFullscreenPass::new(WHITE_WGSL, Stored::SRGB_U8_STRAIGHT, TextureReads::NONE)?;
    pass.label = Some("white".into());
    pass.color_attachment.connect(attachment);
    Ok(graph.add_node(pass))
}

const WHITE_WGSL: &str = r"
@fragment
fn main() -> @location(0) vec4f {
    return vec4f(1.0);
}
";
