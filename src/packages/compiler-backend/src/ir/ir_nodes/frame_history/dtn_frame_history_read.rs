use crate::ir::{DataNode, InputPin, InputPinView, IrNode, OutputPinSpec, impl_ir_node};
use ir_derive::NodePins;
use runtime::operations::prelude::*;

/// Serves a frame from the history ring `history_id`, `frames_ago` frames back
/// (`>= 1`; it cannot return the current frame, which doesn't exist yet when the
/// read runs early in the order). On a miss (warmup, or `frames_ago` beyond the
/// ring's capacity) it runs `fallback`, a generator node. See `102-Frame History Feedback.md`
#[derive(Debug, Clone, NodePins)]
#[pins(manual_default)]
pub struct DtnFrameHistoryRead {
    pub history_id: FrameHistoryId,
    pub fallback: Box<IrNode>,
    pub frames_ago: InputPin<DtyInt>,
}

impl DtnFrameHistoryRead {
    pub fn new(history_id: FrameHistoryId, fallback: IrNode) -> Self {
        Self {
            frames_ago: InputPin::new("frames_ago"),
            history_id,
            fallback: Box::new(fallback),
        }
    }
}

impl DataNode for DtnFrameHistoryRead {
    fn label(&self) -> Option<&str> {
        None
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.input_pins_impl()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.input_pins_mut_impl()
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(DtnFrameHistoryRead => Image, FrameHistoryRead);
