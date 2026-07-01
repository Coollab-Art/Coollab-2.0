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
use compiler_frontend::link::wrap_module_as_subgraph;
use compiler_frontend::shadertoy;
use std::path::Path;
use values::prelude::*;

pub fn test() -> Result<Ir> {
    let mut ctx = IrConstructionCtx::default();
    // Producer: a white disk on black background, its centre moving left->right with iFrame.
    let mut graph = shadertoy::compile(
        r"void mainImage(out vec4 color, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.y;
    float center_x = fract(float(iFrame) * 0.1);
    float dist = distance(uv, vec2(center_x, 0.5));
    color = vec4(vec3(step(dist, 0.15)), 1.0);
}",
        &mut ctx,
    )
    .map_err(|e| e.to_string())?;
    let producer = graph.output().ok_or("shadertoy graph has no output")?;

    // Capture each frame; we only ever read 1 frame ago.
    let history_id = ctx.allocate_frame_history_id();
    let mut write = IrnFrameHistoryWrite::new(history_id, 1);
    write.image.connect_raw(producer);
    graph.add_node(write);

    // Read last frame; transparent before the ring has anything (frame 0).
    let mut read = IrnFrameHistoryRead::new(history_id, transparent_fallback());
    read.frames_ago
        .connect(graph.add_node(IrnConstant::new(IntValue(1))));
    let previous = graph.add_node(read);

    let module = isf::compile(
        Path::new(env!("CARGO_MANIFEST_DIR")),
        DIFFERENCE_ISF,
        "difference.fs",
        &mut ctx,
    )
    .map_err(|e| e.to_string())?;
    let difference = wrap_module_as_subgraph(&mut graph, module);
    graph.connect(difference, "current", producer);
    graph.connect(difference, "previous", previous);
    graph.set_output(difference);
    Ok(ctx.finish(graph))
}

fn transparent_fallback() -> IrnGraph {
    let mut graph = IrnGraph::default();
    let color = graph.add_node(IrnConstant::new(ColorValue {
        r: 0.,
        g: 0.,
        b: 0.,
        a: 0.,
    }));
    let mut flat_color = IrnFlatColor::new();
    flat_color.color.connect_raw(color);
    flat_color.size.connect(graph.add_node(IrnRenderSize));
    let output = graph.add_node(flat_color);
    graph.set_output(output);
    graph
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
