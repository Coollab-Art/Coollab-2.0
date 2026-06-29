use crate::ir::{image_output, ir_input_pins, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// Captures its input image into the frame-history ring `history_id`. Owns
/// `max_frames_ago` - how far back a paired `FrameHistoryRead` is allowed to look
/// (1 for ISF ping-pong feedback); the ring keeps just enough to answer that.
///
/// HACK: it's really a 0-output sink, but the IR requires every node to
/// have exactly one output, so it passes its input image straight through. That
/// tap is NOT needed for ordering or correctness - consumers may read the
/// producer directly (the ISF path does), and force-resolution runs the sink
/// regardless. It's a concrete driver for planned 0-or-many node outputs, after
/// which this becomes a true output-less sink; see
/// `obsidian-vault/Coollab/Loops, secondary OUTPUT pins.md`.
#[derive(Debug, Clone)]
pub struct IrnFrameHistoryWrite {
    pub history_id: FrameHistoryId,
    pub max_frames_ago: usize,
    pub image: IrInputPin<dtype::Image>,
}

impl IrnFrameHistoryWrite {
    pub fn new(history_id: FrameHistoryId, max_frames_ago: usize) -> Self {
        Self {
            history_id,
            max_frames_ago,
            image: IrInputPin::new("image"),
        }
    }
}

impl IrNodeView for IrnFrameHistoryWrite {
    fn label(&self) -> Option<&str> {
        None
    }
    ir_input_pins!(image);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}
