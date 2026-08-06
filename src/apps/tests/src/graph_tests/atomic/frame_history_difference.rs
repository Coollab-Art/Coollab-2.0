//! End-to-end exercise of the frame-history read/write split: a producer (a disk
//! moving left->right with `iFrame`) is captured by `FrameHistoryWrite`, and an
//! ISF shader with two image inputs outputs the difference between the current
//! frame (the producer directly) and `FrameHistoryRead(frames_ago = 1)`
//! (last frame). The result is the disk's moving edges (two crescents) - which
//! only renders right if the read serves the genuine previous frame. The warmup
//! frame (no last frame yet, differenced against the transparent fallback) shows
//! the whole disk.

use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::isf::DtnIsf;
use compiler_frontend::shadertoy::DtnShadertoy;
use std::path::Path;
use values::prelude::*;

pub fn test() -> Result<Ir> {
    let mut main = IrGraph::new();

    // Producer: a white disk on black background, its centre moving left->right with iFrame.
    let moving_disk = main.add_node(DtnShadertoy::new(
        r"
void mainImage(out vec4 color, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.y;
    float center_x = fract(float(iFrame) * 0.1);
    float dist = distance(uv, vec2(center_x, 0.5));
    color = vec4(vec3(step(dist, 0.15)), 1.0);
}",
    ))?;

    // Capture each frame; we only ever read 1 frame ago.
    let history_id = main.ctx_mut().allocate_frame_history_id();
    {
        let mut write_frame = DtnFrameHistoryWrite::new(history_id, 1);
        write_frame.image.connect(moving_disk);
        main.add_node(write_frame);
    }

    // Read last frame; transparent before the ring has anything (frame 0).
    let previous = {
        let mut read = DtnFrameHistoryRead::new(history_id, transparent_fallback()?);
        read.frames_ago
            .connect(main.add_node(DtnConstant::new(IntValue(1))));
        main.add_node(read)
    };

    let difference = {
        let mut node = DtnIsf::new(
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
        node.input_pin("current")?.connect(moving_disk)?;
        node.input_pin("previous")?.connect(previous)?;
        main.add_node(node)?
    };

    main.set_output(difference);
    Ok(Ir::from_graph(main))
}

fn transparent_fallback() -> Result<DataGraph> {
    let mut graph = DataGraph::new();
    let color = graph
        .add_node(DtnConstant::new(ColorValue::new(0., 0., 0., 0.)))
        .output_pin()?;
    let size = graph.add_node(DtnRenderSize).output_pin()?;
    let flat_color = {
        let mut flat_color = DtnFlatColorImage::new();
        flat_color.color.connect(color)?;
        flat_color.size.connect(size)?;
        graph.add_node(flat_color).output_pin()?
    };
    graph.set_output(flat_color);
    Ok(graph)
}
