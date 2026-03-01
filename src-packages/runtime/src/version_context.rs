use crate::prelude::*;
use petgraph::graph::NodeIndex;
use variables::prelude::Blackboard;

/// Context passed to each node's `version()` method.
/// Contains only what's needed to compute a version hash — no wgpu, encoder, or texture_pool.
pub struct VersionContext<'a> {
    pub blackboard: &'a Blackboard,
    pub internal_variables: &'a Blackboard,
    pub node_outputs: &'a HashMap<NodeIndex, NodeOutput>,
    pub id_to_index: &'a HashMap<RuntimeNodeId, NodeIndex>,
    pub render_size: ImageSize,
    pub image_library: &'a ImageLibrary,
    pub resource_store: &'a ResourceStore,
}

impl VersionContext<'_> {
    pub fn node_version(&self, id: &RuntimeNodeId) -> u64 {
        let idx = self.id_to_index[id];
        self.node_outputs[&idx].version
    }

    pub fn variable_version(&self, id: &str) -> u64 {
        self.blackboard.version(id)
    }

    pub fn internal_variable_version(&self, id: &str) -> u64 {
        self.internal_variables.version(id)
    }

    pub fn resource_version(&self, id: &ResourceId) -> Result<u64> {
        self.resource_store.resource_version(id)
    }
}
