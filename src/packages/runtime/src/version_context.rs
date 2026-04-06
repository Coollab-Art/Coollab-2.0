use crate::internal_variables::InternalVariables;
use crate::prelude::*;
use runtime_desc::prelude::InternalVariableId;
use std::hash::{DefaultHasher, Hasher};
use variables::prelude::{VariableIdRef, VariableStore};

/// Context passed to each node's `version()` method.
/// Contains only what's needed to compute a version hash — no wgpu, encoder, or texture_pool.
pub struct VersionContext<'a> {
    pub render_size: ImageSize,
    pub variables: &'a dyn VariableStore,
    pub internal_variables: &'a InternalVariables,
    pub node_outputs: &'a Vec<Option<NodeOutput>>,
    pub image_library: &'a ImageLibrary,
    pub resource_store: &'a ResourceStore,
}

impl<'a> VersionContext<'a> {
    pub fn from(ctx: &'a ExecutionContext<'_>) -> Self {
        Self {
            render_size: ctx.render_size,
            variables: ctx.variables,
            internal_variables: ctx.internal_variables,
            node_outputs: ctx.node_outputs,
            image_library: ctx.image_library,
            resource_store: ctx.resource_store,
        }
    }

    pub fn node_version(&self, id: &RuntimeNodeIndex) -> u64 {
        self.node_outputs[id.0].as_ref().map(|o| o.version).unwrap_or(0)
    }

    pub fn variable_hash(&self, id: &VariableIdRef) -> u64 {
        let mut hasher = DefaultHasher::new();
        if let Some(named_variable) = self.variables.get(id) {
            named_variable.variable.hash_data(&mut hasher);
        }
        hasher.finish()
    }

    pub fn internal_variable_hash(&self, var: InternalVariableId) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.internal_variables.get(var).hash_data(&mut hasher);
        hasher.finish()
    }

    pub fn resource_version(&self, id: &ResourceIndex) -> Result<u64> {
        self.resource_store.resource_version(id)
    }

    pub fn image_library_version(&self, path: &Path) -> Result<u64> {
        self.image_library.version(path)
    }
}
