//! Four million particles pushed by the shipped Push by Image, reading `test_pattern_small.png`
//! four times per particle each step through a filtering function: by hand (four loads per read,
//! the same values on every GPU) or by a hardware sampler (one fetch). What the benchmark times is
//! the difference between the two. The particles start on every pixel of a white image of 2500 by
//! 1600 pixels, drawn tiny over a small render: the image shows them after their first step, a
//! white field, both filters giving the same one. Four million, not the ten million the filter was
//! to be chosen at: a particle kernel dispatches along x only, so a system runs at most 65535
//! workgroups of 64 particles.

use crate::Result;
use crate::graph_tests::particles::rule_instance;
use compiler::gpu_helpers::{
    HirFullscreenPass, HirInitialColorAttachment, ImageFilter, TextureReads,
};
use compiler::hir_graph::*;
use compiler::image::{HirImagePixels, KeepPixelsBy};
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticlePopulation,
    ParticleSources,
};
use compiler::pin::{OutputPin, TypedAtConstruction};
use compiler::plug_unwired_value_inputs_with_constants;
use runtime::operations::wgpu;
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{Encoding, SlotId};
use std::sync::Arc;
use utils::ImageSize;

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
                    id: UiNodePath::of_ui_node(NodeId::new(0, 4)),
                    table: HirImagePixels::table()?,
                }],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.image_filter = image_filter;
        system.population()?.connect(field)?;
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 1)),
                &SlotId::new("image")?,
            )?
            .connect(image)?;
        for (rule, slot, value) in [
            (
                2,
                "color",
                Value::Color(ColorValue::new(1.0, 1.0, 1.0, 1.0)),
            ),
            (3, "size", Value::Number(NumberValue(0.001))),
            (3, "variation", Value::Percentage(PercentageValue(0.0))),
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
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}

/// A white image of 2500 by 1600 pixels: one particle on each.
fn white_image(graph: &mut HirGraph) -> Result<OutputPin<TypedAtConstruction>> {
    let attachment = {
        let mut attachment = HirInitialColorAttachment::new(Encoding::SRGB_U8_STRAIGHT)?;
        attachment.size.connect(
            graph.add_node(HirConstant::new(ImageSizeValue(ImageSize::new(
                2500, 1600,
            )?))),
        );
        attachment
            .clear_color
            .connect(graph.add_node(HirConstant::new(ColorValue::BLACK)));
        graph.add_node(attachment)
    };
    let mut pass = HirFullscreenPass::new(
        WHITE_WGSL,
        wgpu::TextureFormat::Rgba8Unorm,
        TextureReads::NONE,
    )?;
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
