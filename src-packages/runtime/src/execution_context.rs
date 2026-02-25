use crate::prelude::*;
use petgraph::graph::NodeIndex;
use variables::prelude::Blackboard;

/// Context passed to each node during execution.
/// Contains everything a node needs to produce its output.
pub struct ExecutionContext<'a> {
    pub wgpu: &'a WgpuContext,
    pub blackboard: &'a Blackboard,
    pub internal_variables: &'a Blackboard,
    pub node_outputs: &'a HashMap<NodeIndex, RuntimeData>,
    /// Maps RuntimeNodeId (used by descs) to petgraph NodeIndex (used by node_outputs).
    pub id_to_index: &'a HashMap<RuntimeNodeId, NodeIndex>,
    pub render_size: ImageSize,
    /// Shared command encoder for GPU nodes. Created lazily when a GPU node
    /// needs it, flushed when a CPU node needs GPU results or at end of frame.
    pub encoder: &'a mut Option<wgpu::CommandEncoder>,
}
