use crate::ir::{InputPin, InputPinView, IntoIrNode, IrNode, IrNodeView, IrOutputPin, NodeIndex};
use ir_derive::IrInputPins;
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
    pub input_pins: FrameHistoryWritePins,
}

#[derive(Debug, Clone, IrInputPins)]
pub struct FrameHistoryWritePins {
    pub image: InputPin<dtype::Image>,
}

impl IrnFrameHistoryWrite {
    pub fn new(history_id: FrameHistoryId, max_frames_ago: usize) -> Self {
        Self {
            history_id,
            max_frames_ago,
            input_pins: FrameHistoryWritePins::default(),
        }
    }
}

impl IrNodeView for IrnFrameHistoryWrite {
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
        vec![]
    }
}

// An output-less sink: `add_node` returns `()`.
impl IntoIrNode for IrnFrameHistoryWrite {
    type Outputs = ();
    fn into_node(self) -> IrNode {
        IrNode::FrameHistoryWrite(self)
    }
    fn make_outputs(_base: NodeIndex, _node: &IrNode) -> Self::Outputs {}
}
