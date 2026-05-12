use crate::gpu::evaluate_size_expression::RenderSizeEvaluator;
use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use variables::prelude::{VariableIdRef, VariableStore};

/// Context passed to each node's `version()` method.
/// Contains only what's needed to compute a version hash - no wgpu, encoder, or texture_pool.
pub struct VersionContext<'a> {
    pub render_size: ImageSize,
    pub variables: &'a dyn VariableStore,
    pub node_outputs: &'a Vec<Option<NodeOutput>>,
    pub image_library: &'a ImageLibrary,
    pub resource_store: &'a ResourceStore,
    pub input_pins: &'a [NodeOutput],
}

impl<'a> VersionContext<'a> {
    pub fn from(ctx: &'a ExecutionContext<'_>) -> Self {
        Self {
            render_size: ctx.render_size,
            variables: ctx.variables,
            node_outputs: ctx.node_outputs,
            image_library: ctx.image_library,
            resource_store: ctx.resource_store,
            input_pins: ctx.input_pins,
        }
    }

    pub fn node_version(&self, id: &RuntimeNodeIndex) -> Result<u64> {
        let slot = self.node_outputs.get(id.0).ok_or_else(|| {
            format!(
                "RuntimeNodeIndex {} out of bounds (graph/toposort invariant violated)",
                id.0
            )
        })?;
        let output = slot.as_ref().ok_or_else(|| {
            format!(
                "Node {} has no cached output (should be impossible after toposort)",
                id.0
            )
        })?;
        Ok(output.version)
    }

    pub fn variable_hash(&self, id: &VariableIdRef) -> u64 {
        let mut hasher = DefaultHasher::new();
        if let Some(named_variable) = self.variables.get(id) {
            named_variable.variable.hash_data(&mut hasher);
        }
        hasher.finish()
    }

    pub fn resource_version(&self, id: &ResourceIndex) -> Result<u64> {
        self.resource_store.resource_version(id)
    }

    pub fn image_library_version(&self, canonical_path: &CanonicalizedPath) -> u64 {
        self.image_library.version(canonical_path)
    }

    pub fn pin_version(&self, pin_index: usize) -> Result<u64> {
        let pin = self
            .input_pins
            .get(pin_index)
            .ok_or_else(|| format!("Input pin index {} out of bounds", pin_index))?;
        Ok(pin.version)
    }

    /// Hash the cached versions of every input node into `hasher`. Use this
    /// from `RuntimeNode::version()` when a node depends on a known set of
    /// upstream nodes.
    pub fn hash_inputs<'b, I>(&self, inputs: I, hasher: &mut DefaultHasher) -> Result<()>
    where
        I: IntoIterator<Item = &'b RuntimeNodeIndex>,
    {
        for index in inputs {
            self.node_version(index)?.hash(hasher);
        }
        Ok(())
    }

    /// Hash everything a `RenderSizeEvaluator` depends on into `hasher`
    pub fn hash_render_size_dependencies(
        &self,
        evaluator: &RenderSizeEvaluator,
        hasher: &mut DefaultHasher,
    ) {
        if evaluator.depends_on_render_size() {
            self.render_size.hash(hasher);
        }
        for var in evaluator.variables() {
            self.variable_hash(&var.blackboard_id).hash(hasher);
        }
    }
}
