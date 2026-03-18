use crate::prelude::*;
use petgraph::graph::NodeIndex;
use variables::prelude::Blackboard;

/// Context passed to each node's `version()` method.
/// Contains only what's needed to compute a version hash — no wgpu, encoder, or texture_pool.
pub struct VersionContext<'a> {
    pub render_size: ImageSize,
    pub blackboard: &'a Blackboard,
    pub internal_variables: &'a Blackboard,
    pub node_outputs: &'a HashMap<NodeIndex, NodeOutput>,
    pub id_to_index: &'a HashMap<RuntimeNodeId, NodeIndex>,
    pub image_library: &'a ImageLibrary,
    pub resource_store: &'a ResourceStore,
}

impl<'a> VersionContext<'a> {
    pub fn from(ctx: &'a ExecutionContext<'a>) -> Self {
        Self {
            render_size: ctx.render_size,
            blackboard: ctx.blackboard,
            internal_variables: ctx.internal_variables,
            node_outputs: ctx.node_outputs,
            id_to_index: ctx.id_to_index,
            image_library: ctx.image_library,
            resource_store: ctx.resource_store,
        }
    }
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

    pub fn image_library_version(&self, path: &Path) -> Result<u64> {
        self.image_library.version(path)
    }
}
