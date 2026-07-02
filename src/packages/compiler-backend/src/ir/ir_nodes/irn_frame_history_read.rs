use crate::ir::{impl_ir_node, InputPinView, IrInputPin, IrNode, IrNodeView, IrOutputPin};
use ir_derive::IrInputPins;
use runtime::operations::prelude::*;

/// Serves a frame from the history ring `history_id`, `frames_ago` frames back
/// (`>= 1`; it cannot return the current frame, which doesn't exist yet when the
/// read runs early in the order). On a miss (warmup, or `frames_ago` beyond the
/// ring's capacity) it runs `fallback`, a generator node. See `102-Frame History Feedback.md`
#[derive(Debug, Clone)]
pub struct IrnFrameHistoryRead {
    pub history_id: FrameHistoryId,
    pub fallback: Box<IrNode>,
    pub input_pins: FrameHistoryReadPins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct FrameHistoryReadPins {
    pub frames_ago: IrInputPin<dtype::Int>,
}

impl IrnFrameHistoryRead {
    pub fn new(history_id: FrameHistoryId, fallback: IrNode) -> Self {
        Self {
            history_id,
            fallback: Box::new(fallback),
            input_pins: FrameHistoryReadPins::default(),
        }
    }
}

impl IrNodeView for IrnFrameHistoryRead {
    fn label(&self) -> Option<&str> {
        None
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins.views()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins.views_mut()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnFrameHistoryRead => Image, FrameHistoryRead);
