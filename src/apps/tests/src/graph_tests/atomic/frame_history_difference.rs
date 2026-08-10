//! End-to-end exercise of the frame-history read/write split: a producer (a disk
//! moving left->right with `iFrame`) is captured by `FrameHistoryWrite`, and an
//! ISF shader with two image inputs outputs the difference between the current
//! frame (the producer directly) and `FrameHistoryRead(frames_ago = 1)`
//! (last frame). The result is the disk's moving edges (two crescents) - which
//! only renders right if the read serves the genuine previous frame. The warmup
//! frame (no last frame yet, differenced against the transparent fallback) shows
//! the whole disk.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::isf::DtnIsf;
use compiler::shadertoy::DtnShadertoy;
use runtime::operations::prelude::FrameHistoryId;
use std::path::Path;
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    // Producer: a white disk on black background, its centre moving left->right with iFrame.
    let moving_disk = graph.add_node(DtnShadertoy::new(
        r"
    void mainImage(out vec4 color, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.y;
    float center_x = fract(float(iFrame) * 0.1);
    float dist = distance(uv, vec2(center_x, 0.5));
    color = vec4(vec3(step(dist, 0.15)), 1.0);
    }",
    ));

    // Capture each frame; we only ever read 1 frame ago.
    let history_id = FrameHistoryId(0);
    {
        let mut history_write = DtnFrameHistoryWrite::new(history_id, 1);
        history_write.image.connect(moving_disk);
        graph.add_node(history_write);
    }

    // Read last frame; transparent before the ring has anything (frame 0).
    let previous_frame = {
        let mut previous_frame = DtnFrameHistoryRead::new(history_id, transparent_fallback());
        previous_frame
            .frames_ago
            .connect(graph.add_node(DtnConstant::new(IntValue(1))));
        graph.add_node(previous_frame)
    };

    let difference = {
        let mut difference = DtnIsf::new(
            Path::new(env!("CARGO_MANIFEST_DIR")),
            r#"
/*{
"INPUTS": [
    { "NAME": "current", "TYPE": "image" },
    { "NAME": "previous", "TYPE": "image" }
]
}*/
void main() {
    vec4 current_color = IMG_THIS_PIXEL(current);
    vec4 previous_color = IMG_THIS_PIXEL(previous);
    gl_FragColor = vec4(abs(current_color.rgb - previous_color.rgb), 1.0);
}
"#,
            "difference.fs",
        )?;
        difference.input_pin("current")?.connect(moving_disk)?;
        difference.input_pin("previous")?.connect(previous_frame)?;
        graph.add_node(difference)
    };

    graph.set_output(difference);
    Ok(Box::new(graph))
}

fn transparent_fallback() -> DataGraph {
    let mut graph = DataGraph::new();
    let color = graph.add_node(DtnConstant::new(ColorValue::new(0., 0., 0., 0.)));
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
