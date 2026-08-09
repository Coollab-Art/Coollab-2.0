use crate::data_graph::{DataNode, ErasedDataNode};
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Serves a frame from the history ring `history_id`, `frames_ago` frames back
/// (`>= 1`; it cannot return the current frame, which doesn't exist yet when the
/// read runs early in the order). On a miss (warmup, or `frames_ago` beyond the
/// ring's capacity) it runs `fallback`, a generator node. See `102-Frame History Feedback.md`
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnFrameHistoryRead {
    pub history_id: FrameHistoryId,
    /// The generator run on a miss - a separate compilation unit, held
    /// **unexpanded** so `codegen` puts it through the whole chain (see
    /// `compile`). Signature: no parameters, one Image out.
    pub fallback: Box<dyn ErasedDataNode>,
    pub frames_ago: InputPin<DtyInt>,
}

impl DtnFrameHistoryRead {
    pub fn new(history_id: FrameHistoryId, fallback: impl ErasedDataNode + 'static) -> Self {
        dtn_frame_history_read_with_pins!({
            history_id,
            fallback: Box::new(fallback),
        })
    }
}

impl_ir_node!(DtnFrameHistoryRead => Image, FrameHistoryRead);
