use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec};
use runtime::operations::prelude::*;

/// An output-less side-effecting sink: captures its input image into the
/// frame-history ring `history_id`, run by force-resolution regardless of
/// references. Owns `max_frames_ago` - how far back a paired `FrameHistoryRead`
/// is allowed to look (1 for ISF ping-pong feedback); the ring keeps just enough
/// to answer that. Consumers wanting the current frame read its producer directly.
/// See `104-Zero-Output IrNodes.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnFrameHistoryWrite {
    pub history_id: FrameHistoryId,
    pub max_frames_ago: usize,
    pub image: InputPin<DtyImage>,
}

impl DtnFrameHistoryWrite {
    pub fn new(history_id: FrameHistoryId, max_frames_ago: usize) -> Self {
        dtn_frame_history_write_with_pins!({
            history_id,
            max_frames_ago,
        })
    }
}

impl DtnFrameHistoryWrite {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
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
        graph.add_erased_node(self.into_node());
    }
}
