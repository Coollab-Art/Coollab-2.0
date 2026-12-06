//! A scene placed at 10 Hz in the tests' 60 frames per second: it steps once
//! every 6 frames, on the tick's clock. Each tick writes into its state a
//! colour of the tick's frame index, and the scene's output half shows its
//! state as the last tick left it, 0 steps back - so a frame shows the last
//! tick, whatever frame it falls on, and never the magenta seed.

use crate::Result;
use compiler::Callee;
use compiler::hir_graph::*;
use compiler::image::flat_color_initial;
use compiler::ir::*;
use runtime::operations::prelude::{DtyColorImage, StateId};
use shadertoy::HirShadertoy;
use slots::prelude::*;
use slots::{
    BoundTypes, ClockRole, InheritedRole, InputSlot, Interface, OutputSlot, OutputSlotContract,
    ProducedEncoding, SlotId,
};
use std::num::NonZeroUsize;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();
    let rate = graph.add_node(HirConstant::new(FrequencyValue(10.0)));
    let call = HirCall::new(
        "ticking",
        &interface()?,
        &BoundTypes::default(),
        Callee::compiling("a ticking scene", scene()),
        UpdateRate::fixed_with_default_cap(rate),
    )?;
    let call = graph.add_node(call);
    graph.set_output(call.output_pin()?);
    Ok(Box::new(graph))
}

/// What the scene takes: its render size and the frame index of its clock,
/// in the order it reads them.
fn interface() -> Result<Interface> {
    Ok(Interface {
        inputs: vec![
            InputSlot::of_inherited_role(InheritedRole::render_size()),
            InputSlot::of_inherited_role(InheritedRole::Clock(ClockRole::FrameIndex)),
        ],
        outputs: vec![OutputSlot::new(OutputSlotContract::new(
            SlotId::new("image")?,
            slots::LeafType::COLOR_IMAGE,
            ProducedEncoding::AtRuntime,
        ))],
        functions: Vec::new(),
    })
}

/// Writes a colour of its frame index into its state, and shows the state
/// as that write left it.
fn scene() -> HirGraph {
    let mut scene = HirGraph::new();
    let state = StateSpec::<DtyColorImage>::new(
        StateId(0),
        NonZeroUsize::MIN,
        flat_color_initial(ColorValue::new(1., 0., 1., 1.)),
    );
    let image = scene.add_node(
        HirShadertoy::new(
            "void mainImage(out vec4 color, in vec2 coord) {color = vec4(float(iFrame) * 0.25, 0.3, 0.6, 1.0);}",
        )
        .expect("the shader compiles"),
    );
    let mut write = HirStateWrite::new(&state);
    write.next.connect(image);
    scene.add_node(write);
    let mut read = HirStateRead::new(&state);
    read.steps_ago
        .connect(scene.add_node(HirConstant::new(IntegerValue(0))));
    let read = scene.add_node(read);
    scene.set_output(read);
    scene
}
