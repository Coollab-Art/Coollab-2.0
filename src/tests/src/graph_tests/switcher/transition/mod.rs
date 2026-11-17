//! The crossfade. Two flat-colour scenes - red then blue - with a `mix`
//! transition, so a frame mid-switch is a readable blend of the two and the
//! endpoints are exactly one scene or the other.
//!
//! The selector is driven from the clock (`floor(time * 2)`) rather than from a
//! variable, because a switch is an *event in time* and the harness sets a
//! variant's variables once for the whole run. This is what the `active_scene`
//! pin buys over the ambient variable it replaced: the graph can compute it.
//!
//! The switch therefore happens at t = 0.5 s = frame 30, and with a 0.25 s
//! duration the crossfade runs to frame 45. The frames sampled sit at the start,
//! three points inside, and past the end. Frame 30 is exactly progress 0, so it
//! must be pure red - the same endpoint check the ISF transition tests make.

use crate::Result;
use compiler::data_graph::*;
use compiler::gpu_helpers::{
    DtnConstantSampler, DtnFullscreenPass, DtnInitialColorAttachment, NO_ANISOTROPY,
};
use compiler::ir::*;
use compiler::pin::OutputPin;
use runtime::operations::prelude::{
    DtyImage, DtyInteger, DtyNumber, DtyTime, MipmapMode, RoundingMode, SamplerAddressModes,
    SamplerFilter, TimeComponent, TimeUnit,
};
use runtime::operations::wgpu;
use slots::prelude::*;
use variables::prelude::{NamedVariable, VariableId};

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let time = graph.add_node(DtnVariable::<DtyTime>::new(
        VariableId("time".to_owned()),
        NamedVariable {
            name: "time".to_owned(),
            value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
        },
    ));

    let mut switcher = DtnSwitcher::new();
    let scene_index = scene_index_over_time(&mut graph, time)?;
    switcher.active_scene.connect(scene_index);
    switcher
        .reset_time_on_scene_change
        .connect(graph.add_node(DtnConstant::new(BoolValue(true))));
    for color in [
        ColorValue::new(1.0, 0.0, 0.0, 1.0),
        ColorValue::new(0.0, 0.0, 1.0, 1.0),
    ] {
        switcher.add_scene(Box::new(flat_color_scene(color)));
    }
    // The clock and the duration exist only once there is a transition, and are
    // reached by name like any pin a node builds rather than declares.
    switcher.set_transition(Some(Box::new(crossfade()?)));
    switcher.input_pin("time")?.connect(time)?;
    switcher
        .input_pin("transition_duration")?
        .connect(graph.add_node(DtnConstant::new(NumberValue(0.25))))?;

    let switcher = graph.add_node(switcher);
    graph.set_output(switcher);
    Ok(Box::new(graph))
}

/// `floor(time * 2)`, as an Int - the scene changes every half second, which
/// puts a switch inside a short test run.
fn scene_index_over_time(
    graph: &mut DataGraph,
    time: OutputPin<DtyTime>,
) -> Result<OutputPin<DtyInteger>> {
    let seconds = {
        let mut convert = DtnConvertTimeToFloat::new(TimeComponent::Time, TimeUnit::Seconds);
        convert.time.connect(time);
        graph.add_node(convert)
    };
    let index = {
        let mut expression = DtnMathExpression::new("{seconds} * 2");
        expression.input_pin("seconds")?.connect(seconds)?;
        graph.add_node(expression)
    };
    let mut to_int = DtnConvertFloatToInt::new(RoundingMode::Floor);
    to_int.float.connect(index);
    Ok(graph.add_node(to_int))
}

/// One scene: a single colour filling the render size.
fn flat_color_scene(color: ColorValue) -> DataGraph {
    let mut scene = DataGraph::new();
    let mut flat_color = DtnFlatColorImage::new();
    flat_color
        .color
        .connect(scene.add_node(DtnConstant::new(color)));
    flat_color.size.connect(scene.add_node(DtnRenderSize));
    let image = scene.add_node(flat_color);
    scene.set_output(image);
    scene
}

/// `(startImage, endImage, progress) -> image`, the signature every transition
/// must have. The three parameters are the graph's input pins; the switcher
/// supplies them per frame.
fn crossfade() -> Result<DataGraph> {
    let mut transition = DataGraph::new();
    let start = transition.add_parameter::<DtyImage>("startImage");
    let end = transition.add_parameter::<DtyImage>("endImage");
    let progress = transition.add_parameter::<DtyNumber>("progress");
    let render_size = transition.add_node(DtnRenderSize);

    let sampler = transition.add_node(DtnConstantSampler::new(
        SamplerFilter::Linear,
        MipmapMode::Off,
        NO_ANISOTROPY,
        SamplerAddressModes::default(),
    ));
    let attachment = {
        let mut attachment = DtnInitialColorAttachment::new(FORMAT);
        attachment.size.connect(render_size);
        attachment
            .clear_color
            .connect(transition.add_node(DtnConstant::new(ColorValue::TRANSPARENT)));
        transition.add_node(attachment)
    };

    let mut pass = DtnFullscreenPass::new(include_str!("./crossfade.wgsl"), FORMAT)?;
    pass.label = Some("Crossfade".into());
    pass.color_attachment.connect(attachment);
    pass.input_pin("t_start")?.connect(start)?;
    pass.input_pin("t_end")?.connect(end)?;
    pass.input_pin("s_scene")?.connect(sampler)?;
    pass.input_pin("progress")?.connect(progress)?;
    let blended = transition.add_node(pass);

    transition.set_output(blended);
    Ok(transition)
}
