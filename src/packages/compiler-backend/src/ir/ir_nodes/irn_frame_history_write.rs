use crate::ir::{ir_input_pins, IrInputPin, IrNodeView, IrOutputPin};
use runtime::operations::prelude::*;

/// An output-less side-effecting sink: captures its input image into the
/// frame-history ring `history_id`, run by force-resolution regardless of
/// references. Owns `max_frames_ago` - how far back a paired `FrameHistoryRead`
/// is allowed to look (1 for ISF ping-pong feedback); the ring keeps just enough
/// to answer that. Consumers wanting the current frame read its producer directly.
/// See `104-Zero-Output IrNodes.md`.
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
        vec![]
    }
}
