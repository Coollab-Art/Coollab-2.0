use crate::ir::{
    DataNode, InputPin, InputPinView, IntoIrNode, IrGraph, IrNode, OutputPinSpec, TypedDataNode,
};
use ir_derive::InputPins;
use runtime::operations::prelude::*;

/// An output-less side-effecting sink: captures its input image into the
/// frame-history ring `history_id`, run by force-resolution regardless of
/// references. Owns `max_frames_ago` - how far back a paired `FrameHistoryRead`
/// is allowed to look (1 for ISF ping-pong feedback); the ring keeps just enough
/// to answer that. Consumers wanting the current frame read its producer directly.
/// See `104-Zero-Output IrNodes.md`.
#[derive(Debug, Clone, InputPins)]
#[pins(manual_default)]
pub struct DtnFrameHistoryWrite {
    pub history_id: FrameHistoryId,
    pub max_frames_ago: usize,
    pub image: InputPin<DtyImage>,
}

impl DtnFrameHistoryWrite {
    pub fn new(history_id: FrameHistoryId, max_frames_ago: usize) -> Self {
        Self {
            image: InputPin::new("image"),
            history_id,
            max_frames_ago,
        }
    }
}

impl DataNode for DtnFrameHistoryWrite {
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
        vec![]
    }
}

// An output-less sink: `add_node` returns `()`.
impl IntoIrNode for DtnFrameHistoryWrite {
    fn into_node(self) -> IrNode {
        IrNode::FrameHistoryWrite(self)
    }
}

/// A sink: it captures a frame and produces nothing.
impl TypedDataNode for DtnFrameHistoryWrite {
    type Outputs = ();
    fn expand_into(self, graph: &mut IrGraph) {
        graph.push(self.into_node());
    }
}
