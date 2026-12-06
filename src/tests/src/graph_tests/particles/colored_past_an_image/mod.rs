//! Colour from an image past its extent: the shipped Spawn at Rate and Init Position in Box
//! scatter particles over the whole of a 16:9 render, and the shipped Color from Image colours
//! each as `test_pattern_vertical.png` is where it stands - a tall image spanning the render's
//! height, centred, so a wide band on each side lies past its extent, where it is what the root's
//! input `outside` says. Frame 30 shows the pattern stippled in the middle and, on each side,
//! nothing (`transparent`), the pattern flipped at its edges (`mirror`) or copied edge to edge
//! (`repeat`). Filtered by hand and by a hardware sampler, the two the same: a hardware sampler
//! clamping where the hand filter mirrors would show the pattern's edge stretched instead.

use crate::Result;
use crate::graph_tests::particles::rule_instance;
use compiler::gpu_helpers::ImageFilter;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::particles::{
    Dimension, HirParticleSprites, HirParticleSystem, MinRateFrom, ParticleSources,
};
use compiler::particles::{ParticleShape, add_shape_drawing};
use compiler::plug_unwired_value_inputs_with_constants;
use glam::DVec2;
use runtime::operations::prelude::{DataType, DtyOutside};
use runtime::{NodeId, UiNodePath};
use slots::prelude::*;
use slots::{EnumValueBridge, Outside, SlotId};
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

pub fn test_filtered_by_hand() -> Result<Box<dyn ErasedHirNode>> {
    colored(ImageFilter::ByHand)
}

pub fn test_filtered_by_hardware() -> Result<Box<dyn ErasedHirNode>> {
    colored(ImageFilter::Hardware)
}

fn colored(image_filter: ImageFilter) -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let outside = graph.add_parameter_with_default::<DtyOutside>(
        "outside",
        Outside::Transparent.to_value(),
        Outside::editing_spec(),
    );
    let image = {
        let mut decode = HirDecodeImage::new();
        decode
            .data
            .connect(graph.add_node(HirEmbeddedFile::new(Arc::new(
                include_bytes!("../../../../test-images/test_pattern_vertical.png").to_vec(),
            ))));
        let decoded = graph.add_node(decode);
        let mut spanned = HirSpanImage::new(DataType::COLOR_IMAGE);
        spanned.image.connect(decoded)?;
        spanned.outside.connect(outside);
        graph.add_node(spanned)
    };
    let spawn = rule_instance(1, shipped!("Spawn at Rate"))?;
    let color = rule_instance(2, shipped!("Color from Image"))?;
    let size = rule_instance(3, shipped!("Init Size"))?;
    let position = rule_instance(4, shipped!("Init Position in Box"))?;
    let particles = {
        let mut system = HirParticleSystem::new(
            Dimension::Two,
            ParticleSources {
                rules: vec![spawn, color, size, position],
                ..ParticleSources::default()
            },
            MinRateFrom::Rules,
        )?;
        system.image_filter = image_filter;
        system
            .rule_input(
                &UiNodePath::of_ui_node(NodeId::new(0, 2)),
                &SlotId::new("image")?,
            )?
            .connect(image)?;
        for (rule, slot, value) in [
            (1, "rate", Value::Number(NumberValue(6000.0))),
            (3, "size", Value::Number(NumberValue(0.04))),
            (3, "variation", Value::Percentage(PercentageValue(0.0))),
            (4, "center", Value::Vector2(Vector2Value(DVec2::ZERO))),
            // The render's whole extent: 16:9, 2 units tall.
            (
                4,
                "size",
                Value::Vector2(Vector2Value(DVec2::new(3.56, 2.0))),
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
            .connect(add_shape_drawing(&mut graph, ParticleShape::Disk)?)?;
        plug_unwired_value_inputs_with_constants(&mut graph, &mut sprites)?;
        graph.add_node(sprites)
    };
    graph.set_output(sprites);
    Ok(Box::new(graph))
}
