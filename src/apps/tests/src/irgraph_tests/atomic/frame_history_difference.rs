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
use compiler_frontend::isf;
use compiler_frontend::shadertoy;
use std::path::Path;
use values::prelude::*;

pub fn test() -> Result<Ir> {
    let mut ctx = IrConstructionCtx::default();
    let mut main = IrnGraph::default();

    // Producer: a white disk on black background, its centre moving left->right with iFrame.
    let moving_disk = main.add_node(
        shadertoy::compile(
            r"void mainImage(out vec4 color, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.y;
    float center_x = fract(float(iFrame) * 0.1);
    float dist = distance(uv, vec2(center_x, 0.5));
    color = vec4(vec3(step(dist, 0.15)), 1.0);
}",
            &mut ctx,
        )
        .map_err(|e| e.to_string())?,
    );

    // Capture each frame; we only ever read 1 frame ago.
    let history_id = ctx.allocate_frame_history_id();
    {
        let mut write_frame = IrnFrameHistoryWrite::new(history_id, 1);
        write_frame.input_pins.image.connect_raw(moving_disk);
        main.add_node(write_frame);
    }

    // Read last frame; transparent before the ring has anything (frame 0).
    let previous = {
        let mut read = IrnFrameHistoryRead::new(history_id, transparent_fallback());
        read.input_pins
            .frames_ago
            .connect(main.add_node(IrnConstant::new(IntValue(1))));
        main.add_node(read)
    };

    let difference = {
        let mut node = isf::compile(
            Path::new(env!("CARGO_MANIFEST_DIR")),
            DIFFERENCE_ISF,
            "difference.fs",
            &mut ctx,
        )
        .map_err(|e| e.to_string())?;
        node.input_pin("current").connect(moving_disk);
        node.input_pin("previous").connect(previous);
        main.add_node(node)
    };

    main.set_output(difference);
    Ok(ctx.finish(main))
}

fn transparent_fallback() -> IrNode {
    let mut graph = IrnGraph::default();
    let color = graph.add_node(IrnConstant::new(ColorValue {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 0.,
    }));
    let mut flat_color = IrnFlatColor::default();
    flat_color.input_pins.color.connect_raw(color);
    flat_color
        .input_pins
        .size
        .connect(graph.add_node(IrnRenderSize));
    let output = graph.add_node(flat_color);
    graph.set_output(output);
    graph.into_node()
}

const DIFFERENCE_ISF: &str = r#"/*{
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
"#;
