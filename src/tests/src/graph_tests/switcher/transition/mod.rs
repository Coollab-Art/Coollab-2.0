//! The crossfade. Two flat-colour scenes - red then blue - with a `mix`
//! transition, so a frame mid-switch is a readable blend of the two and the
//! endpoints are exactly one scene or the other.
//!
//! The selector is driven from the clock (`floor(time * 2)`) rather than from an
//! input of the root, because a switch is an *event in time* and the harness
//! gives a variant's inputs once for the whole run. This is what the
//! `selection` pin buys over the ambient variable it replaced: the graph can
//! compute it.
//!
//! The switch therefore happens at t = 0.5 s = frame 30, and with a 0.25 s
//! duration the crossfade runs to frame 45. The frames sampled sit at the start,
//! three points inside, and past the end. Frame 30 is exactly progress 0, so it
//! must be pure red - the same endpoint check the ISF transition tests make.

use crate::Result;
use compiler::gpu_helpers::TextureReads;
use compiler::gpu_helpers::{
    HirConstantSampler, HirFullscreenPass, HirInitialColorAttachment, NO_ANISOTROPY,
};
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::pin::OutputPin;
use runtime::operations::prelude::{
    DataType, DtyColorImage, DtyEnum, DtyInteger, DtyNumber, MipmapMode, SamplerAddressModes,
    SamplerFilter, WhileHidden,
};
use runtime::Key;
use slots::prelude::*;
use slots::{AcceptedEncodings, Encoding, ResolvedConversion, Rounding, Stored};
use slots::{ClockRole, InheritedRole};

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let mut switcher = HirSwitcher::new();
    let scene_index = scene_index_over_time(&mut graph)?;
    switcher.selection.connect(scene_index);
    super::add_columns(&mut switcher, 0..2)?;
    for (color, column) in [
        ColorValue::new(1.0, 0.0, 0.0, 1.0),
        ColorValue::new(0.0, 0.0, 1.0, 1.0),
    ]
    .into_iter()
    .zip(0_u64..)
    {
        switcher.add_clip(
            super::column(column),
            Key::of(&column),
            WhileHidden::Resume,
            Box::new(flat_color_scene(color)),
        )?;
    }
    // The duration exists only once there is a transition, and is reached by
    // name like any pin a node builds rather than declares; the clock its
    // progress follows is the graph's own, forwarded.
    switcher.set_transition(Some(Box::new(crossfade()?)));
    switcher
        .input_pin("transition_duration")?
        .connect(graph.add_node(HirConstant::new(DurationValue::from_seconds_f64(0.25))))?;

    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);
    Ok(Box::new(graph))
}

/// The column `floor(time * 2)` - the scene changes every half second,
/// which puts a switch inside a short test run.
fn scene_index_over_time(graph: &mut HirGraph) -> Result<OutputPin<DtyEnum>> {
    // TODO(Switcher) read `current_time`, now that a time can feed a math
    // expression, read in seconds (`slots::ReadOut::InTimeUnit`): `frame_index / 30`
    // is the same at the tests' 60 frames per second.
    let frame_index = {
        let frame_index = graph.role_parameter(&InheritedRole::Clock(ClockRole::FrameIndex));
        let mut convert = HirConvertTo::<DtyNumber>::new_from(DataType::INTEGER);
        convert.input.connect(frame_index)?;
        graph.add_node(convert)
    };
    let index = {
        let mut expression = HirMathExpression::new("{frame_index} / 30");
        expression.input_pin("frame_index")?.connect(frame_index)?;
        graph.add_node(expression)
    };
    let mut to_int = HirConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
    to_int.conversion = ResolvedConversion::number_rounded(Rounding::Floor);
    to_int.input.connect(index)?;
    let place = graph.add_node(to_int);
    super::selection_at(graph, place, 2)
}

/// One scene: a single colour filling the render size.
fn flat_color_scene(color: ColorValue) -> HirGraph {
    let mut scene = HirGraph::new();
    let mut flat_color = HirFlatColorImage::new();
    flat_color
        .color
        .connect(scene.add_node(HirConstant::new(color)));
    flat_color.size.connect(scene.render_size());
    let image = scene.add_node(flat_color);
    scene.set_output(image);
    scene
}

/// `(from, to, progress) -> image`, the signature every transition
/// must have. The three parameters are the graph's input pins; the switcher
/// supplies them per frame.
fn crossfade() -> Result<HirGraph> {
    let mut transition = HirGraph::new();
    let from = transition.add_parameter::<DtyColorImage>("from");
    let to = transition.add_parameter::<DtyColorImage>("to");
    let progress = transition.add_parameter::<DtyNumber>("progress");
    let render_size = transition.render_size();

    let sampler = transition.add_node(HirConstantSampler::new(
        SamplerFilter::Linear,
        MipmapMode::Off,
        NO_ANISOTROPY,
        SamplerAddressModes::default(),
    ));
    let attachment = {
        let attachment = HirInitialColorAttachment::transparent(
            &mut transition,
            Stored::SRGB_U8_STRAIGHT,
            render_size,
        );
        transition.add_node(attachment)
    };

    let mut pass = HirFullscreenPass::new(
        include_str!("./crossfade.wgsl"),
        Stored::SRGB_U8_STRAIGHT,
        TextureReads::All(AcceptedEncodings::only(Encoding::SRGB_STRAIGHT_IN_RANGE)),
    )?;
    pass.label = Some("Crossfade".into());
    pass.color_attachment.connect(attachment);
    pass.input_pin("t_start")?.connect(from)?;
    pass.input_pin("t_end")?.connect(to)?;
    pass.input_pin("s_scene")?.connect(sampler)?;
    pass.input_pin("progress")?.connect(progress)?;
    let blended = transition.add_node(pass);

    transition.set_output(blended);
    Ok(transition)
}
