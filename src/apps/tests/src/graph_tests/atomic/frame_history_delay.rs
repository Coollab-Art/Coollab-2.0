//! End-to-end proof that the frame-history ring serves frames N>2 back (not just
//! ping-pong's last frame). A producer whose colour encodes frame index is captured
//! by `FrameHistoryWrite`; the graph outputs `FrameHistoryRead(frames_ago = 10)`,
//! so frame F shows the producer's colour from frame F-10 (magenta before the
//! ring has filled).

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::shadertoy::DtnShadertoy;
use runtime::operations::prelude::FrameHistoryId;
use values::prelude::*;

// TODO(Text) the test image should be showing the frame index as text in the middle of the image. This makes it a lot easier to visually confirm the thing is working as expected.

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // Each frame is a distinct colour (red channel steps with iFrame).
    let image = graph.add_node(DtnShadertoy::new(
        "void mainImage(out vec4 color, in vec2 coord) {color = vec4(float(iFrame) * 0.05, 0.3, 0.6, 1.0);}",
    ));

    // Capture every produced frame; FRAMES_AGO is exactly the lookback we read.
    let history_id = FrameHistoryId(0);
    {
        let mut history_write = DtnFrameHistoryWrite::new(history_id, FRAMES_AGO as usize);
        history_write.image.connect(image);
        graph.add_node(history_write);
    }

    // Output the frame from FRAMES_AGO frames ago; magenta during warmup.
    let delayed_image = {
        let mut delayed_image = DtnFrameHistoryRead::new(history_id, magenta_fallback());
        delayed_image
            .frames_ago
            .connect(graph.add_node(DtnConstant::new(IntValue(FRAMES_AGO))));
        graph.add_node(delayed_image)
    };

    graph.set_output(delayed_image);
    Ok(Box::new(graph))
}

fn magenta_fallback() -> DataGraph {
    let mut graph = DataGraph::new();
    let color = graph.add_node(DtnConstant::new(ColorValue::new(1., 0., 1., 1.)));
    let size = graph.add_node(DtnRenderSize);
    let flat_color = {
        let mut flat_color = DtnFlatColorImage::new();
        flat_color.color.connect(color);
        flat_color.size.connect(size);
        graph.add_node(flat_color)
    };
    graph.set_output(flat_color);
    graph
}

const FRAMES_AGO: i32 = 10;
