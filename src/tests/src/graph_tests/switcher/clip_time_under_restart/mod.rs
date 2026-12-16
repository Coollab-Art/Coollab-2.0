//! A clip keeps a clock of its own, restarted on its return under `Restart`. Column 0 holds a
//! clip shown as a grey as bright as the seconds its own clock reached (its frames over 60),
//! column 1 a red one; the selection, computed from the clock, shows column 0 for frames 0 to
//! 19, column 1 for 20 to 39, and column 0 again from 40.
//!
//! Frame 10 is the clip 10 frames in, a dark grey; frame 30 the red clip; frame 50 the clip
//! restarted 10 frames ago, the same dark grey as frame 10 - resumed, it would be 30 frames in.

use crate::Result;
use compiler::gpu_helpers::{HirFullscreenPass, HirInitialColorAttachment, TextureReads};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::OutputPin;
use runtime::Key;
use runtime::operations::prelude::{DataType, DtyEnum, DtyInteger, DtyNumber, WhileHidden};
use slots::prelude::*;
use slots::{ClockRole, InheritedRole, ResolvedConversion, Rounding, Stored};

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let mut switcher = HirSwitcher::new();
    switcher.selection.connect(column_over_time(&mut graph)?);
    super::add_columns(&mut switcher, 0..2)?;
    let [grey, red] = [0, 1].map(super::column);
    switcher.add_clip(
        grey,
        Key::of(&0),
        WhileHidden::Restart,
        Box::new(grey_of_its_own_time()?),
    )?;
    switcher.add_clip(
        red,
        Key::of(&1),
        WhileHidden::Restart,
        Box::new(red_scene()),
    )?;

    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);
    Ok(Box::new(graph))
}

/// `floor(frame / 20) mod 2`: column 0, then 1, then 0 again, 20 frames each.
fn column_over_time(graph: &mut HirGraph) -> Result<OutputPin<DtyEnum>> {
    let frame = frame_index_as_a_number(graph)?;
    let column = {
        let mut expression =
            HirMathExpression::new("floor({frame} / 20) - 2 * floor({frame} / 40)");
        expression.input_pin("frame")?.connect(frame)?;
        graph.add_node(expression)
    };
    let mut to_int = HirConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
    to_int.conversion = ResolvedConversion::number_rounded(Rounding::Floor);
    to_int.input.connect(column)?;
    let place = graph.add_node(to_int);
    super::selection_at(graph, place, 2)
}

/// The index of the frame `graph`'s clock is on, as a Number.
fn frame_index_as_a_number(graph: &mut HirGraph) -> Result<OutputPin<DtyNumber>> {
    let frame_index = graph.role_parameter(&InheritedRole::Clock(ClockRole::FrameIndex));
    let mut convert = HirConvertTo::<DtyNumber>::new_from(DataType::INTEGER);
    convert.input.connect(frame_index)?;
    Ok(graph.add_node(convert))
}

/// A grey as bright as the seconds the clip's own clock reached, at the tests' 60 frames per
/// second: its frame index over 60.
fn grey_of_its_own_time() -> Result<HirGraph> {
    let mut scene = HirGraph::new();
    let seconds = {
        let frame = frame_index_as_a_number(&mut scene)?;
        let mut expression = HirMathExpression::new("{frame} / 60");
        expression.input_pin("frame")?.connect(frame)?;
        scene.add_node(expression)
    };
    let render_size = scene.render_size();
    let attachment = {
        let attachment = HirInitialColorAttachment::transparent(
            &mut scene,
            Stored::SRGB_U8_STRAIGHT,
            render_size,
        );
        scene.add_node(attachment)
    };
    let mut pass = HirFullscreenPass::new(
        include_str!("./grey.wgsl"),
        Stored::SRGB_U8_STRAIGHT,
        TextureReads::NONE,
    )?;
    pass.label = Some("Grey of its time".into());
    pass.color_attachment.connect(attachment);
    pass.input_pin("brightness")?.connect(seconds)?;
    let grey = scene.add_node(pass);
    scene.set_output(grey);
    Ok(scene)
}

/// A flat red filling the render size.
fn red_scene() -> HirGraph {
    let mut scene = HirGraph::new();
    let mut flat_color = HirFlatColorImage::new();
    flat_color
        .color
        .connect(scene.add_node(HirConstant::new(ColorValue::new(0.9, 0.1, 0.1, 1.0))));
    flat_color.size.connect(scene.render_size());
    let image = scene.add_node(flat_color);
    scene.set_output(image);
    scene
}
