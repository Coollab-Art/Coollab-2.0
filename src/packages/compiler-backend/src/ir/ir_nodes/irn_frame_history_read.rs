use crate::ir::{IrInputPin, IrNode, IrNodeView, IrOutputPin, image_output, ir_input_pins};
use runtime::operations::prelude::*;

/// Serves a frame from the history ring `history_id`, `frames_ago` frames back
/// (`>= 1`; it cannot return the current frame, which doesn't exist yet when the
/// read runs early in the order). On a miss (warmup, or `frames_ago` beyond the
/// ring's capacity) it runs `fallback`, a generator node. See `102-Frame History Feedback.md`
#[derive(Debug, Clone)]
pub struct IrnFrameHistoryRead {
    pub history_id: FrameHistoryId,
    pub frames_ago: IrInputPin<dtype::Int>,
    pub fallback: Box<IrNode>,
}

impl IrnFrameHistoryRead {
    pub fn new(history_id: FrameHistoryId, fallback: IrNode) -> Self {
        Self {
            history_id,
            frames_ago: IrInputPin::new("frames_ago"),
            fallback: Box::new(fallback),
        }
    }
}

impl IrNodeView for IrnFrameHistoryRead {
    fn label(&self) -> Option<&str> {
        None
    }
    ir_input_pins!(frames_ago);
    fn output_pins(&self) -> Vec<IrOutputPin> {
        image_output()
    }
}
