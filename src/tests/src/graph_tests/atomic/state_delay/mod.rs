//! End-to-end proof that an image state serves frames N>2 back (not just
//! ping-pong's last frame). A producer whose colour encodes frame index is written
//! by `DtnStateWrite`; the graph outputs `DtnStateRead(steps_ago = 10)`, so frame
//! F shows the producer's colour from frame F-10 (magenta, the state's initial
//! value, before its history has filled).

use crate::Result;
use compiler::data_graph::*;
use compiler::image::flat_color_initial;
use compiler::ir::*;
use runtime::operations::prelude::{DtyColorImage, StateId};
use shadertoy::DtnShadertoy;
use slots::prelude::*;
use std::num::NonZeroUsize;

// TODO(Text) the test image should be showing the frame index as text in the middle of the image. This makes it a lot easier to visually confirm the thing is working as expected.

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // Each frame is a distinct colour (red channel steps with iFrame).
    let image = graph.add_node(DtnShadertoy::new(
        "void mainImage(out vec4 color, in vec2 coord) {color = vec4(float(iFrame) * 0.05, 0.3, 0.6, 1.0);}",
    )?);

    // Every produced frame, STEPS_AGO deep: exactly the lookback we read.
    // Magenta until written that far back.
    let state = StateSpec::<DtyColorImage>::new(
        StateId(0),
        NonZeroUsize::new(STEPS_AGO as usize).unwrap(),
        flat_color_initial(ColorValue::new(1., 0., 1., 1.)),
    );
    {
        let mut write = DtnStateWrite::new(&state);
        write.next.connect(image);
        graph.add_node(write);
    }

    // Output the frame from STEPS_AGO steps ago.
    let delayed_image = {
        let mut delayed_image = DtnStateRead::new(&state);
        delayed_image
            .steps_ago
            .connect(graph.add_node(DtnConstant::new(IntegerValue(STEPS_AGO.into()))));
        graph.add_node(delayed_image)
    };

    graph.set_output(delayed_image);
    Ok(Box::new(graph))
}

const STEPS_AGO: i32 = 10;
