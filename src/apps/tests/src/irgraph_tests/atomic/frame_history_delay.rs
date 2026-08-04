//! End-to-end proof that the frame-history ring serves frames N>2 back (not just
//! ping-pong's last frame). A producer whose colour encodes frame index is captured
//! by `FrameHistoryWrite`; the graph outputs `FrameHistoryRead(frames_ago = 10)`,
//! so frame F shows the producer's colour from frame F-10 (magenta before the
//! ring has filled).

use crate::Result;
use compiler_backend::ir::*;
use compiler_frontend::shadertoy;
use values::prelude::*;

// TODO(Text) the test image should be showing the frame index as text in the middle of the image. This makes it a lot easier to visually confirm the thing is working as expected.

const FRAMES_AGO: i32 = 10;

pub fn test() -> Result<Ir> {
    let mut main = IrGraph::new();

    // Each frame is a distinct colour (red channel steps with iFrame).
    let image = {
        let stepping_color = shadertoy::compile(
            "void mainImage(out vec4 color, in vec2 coord) {color = vec4(float(iFrame) * 0.05, 0.3, 0.6, 1.0);}",
            main.ctx_mut(),
        )?;
        main.add_node(stepping_color).output_pin()?
    };

    // Capture every produced frame; FRAMES_AGO is exactly the lookback we read.
    let history_id = main.ctx_mut().allocate_frame_history_id();
    {
        let mut write = DtnFrameHistoryWrite::new(history_id, FRAMES_AGO as usize);
        write.input_pins.image.connect(image)?;
        main.add_node(write);
    }

    // Output the frame from FRAMES_AGO frames ago; magenta during warmup.
    let read = {
        let mut read = DtnFrameHistoryRead::new(history_id, magenta_fallback()?);
        read.input_pins
            .frames_ago
            .connect(main.add_node_constant(IntValue(FRAMES_AGO)));
        main.add_node(read)
    };
    main.set_output(read);

    Ok(Ir::from_graph(main))
}

fn magenta_fallback() -> Result<IrNode> {
    Ok(subgraph(|graph| {
        let color = graph.add_node_constant(ColorValue::new(1., 0., 1., 1.));
        let mut flat_color = DtnFlatColor::new();
        flat_color.input_pins.color.connect(color);
        flat_color
            .input_pins
            .size
            .connect(graph.add_node(DtnRenderSize));
        Ok(graph.add_node(flat_color))
    })?)
}
