//! A scene placed at 10 Hz in the tests' 60 frames per second: it steps once
//! every 6 frames, on the tick's clock. Each tick writes into its state a
//! colour of the tick's frame index, and the scene shows its state one step
//! back - magenta, its initial value, until two ticks ran - so a frame shows
//! the tick before the last, whatever frame it falls on.

use crate::Result;
use compiler::Callee;
use compiler::data_graph::*;
use compiler::image::flat_color_initial;
use compiler::ir::*;
use runtime::operations::UpdateRate;
use runtime::operations::prelude::{DtyImage, StateId};
use shadertoy::DtnShadertoy;
use slots::prelude::*;
use slots::{
    ClockRole, InheritedRole, InputSlot, Interface, OutputSlot, OutputSlotContract, SlotId,
};
use std::num::NonZeroUsize;
use std::sync::Arc;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();
    let mut call = DtnCall::new("ticking", &interface()?, ticking_scene())?;
    call.set_update_rate(UpdateRate::fixed_at(10.0)?);
    let call = graph.add_node(call);
    graph.set_output(call);
    Ok(Box::new(graph))
}

/// What the scene takes: its render size and the frame index of its clock,
/// in the order it reads them.
fn interface() -> Result<Interface> {
    Ok(Interface {
        inputs: vec![
            InputSlot::of_inherited_role(InheritedRole::render_size())?,
            InputSlot::of_inherited_role(InheritedRole::Clock(ClockRole::FrameIndex))?,
        ],
        outputs: vec![OutputSlot::new(OutputSlotContract::new(
            SlotId::new("image")?,
            slots::SlotType::IMAGE,
            None,
        ))],
    })
}

fn ticking_scene() -> Callee {
    let scene: Arc<dyn ErasedDataNode> = Arc::new(scene());
    Callee::new("a ticking scene", None, move |task| {
        let scene = scene.clone_box();
        Box::pin(async move { compiler::compile(scene, task).await })
    })
}

/// Writes a colour of its frame index into its state, and shows the state
/// one step back.
fn scene() -> DataGraph {
    let mut scene = DataGraph::new();
    let state = StateSpec::<DtyImage>::new(
        StateId(0),
        NonZeroUsize::MIN,
        flat_color_initial(ColorValue::new(1., 0., 1., 1.)),
    );
    let image = scene.add_node(
        DtnShadertoy::new(
            "void mainImage(out vec4 color, in vec2 coord) {color = vec4(float(iFrame) * 0.25, 0.3, 0.6, 1.0);}",
        )
        .expect("the shader compiles"),
    );
    let mut write = DtnStateWrite::new(&state);
    write.next.connect(image);
    scene.add_node(write);
    let mut read = DtnStateRead::new(&state);
    read.steps_ago
        .connect(scene.add_node(DtnConstant::new(IntegerValue(1))));
    let read = scene.add_node(read);
    scene.set_output(read);
    scene
}
