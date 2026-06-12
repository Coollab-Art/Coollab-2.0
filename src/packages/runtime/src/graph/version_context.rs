use crate::gpu::evaluate_size_expression::RenderSizeEvaluator;
use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use values::prelude::hash_value;
use variables::prelude::{VariableIdRef, VariableStore};

/// Non-input ambient state passed to `RuntimeNode::version` (variables,
/// render size, image library, resources). Input versions arrive via the
/// `inputs` parameter — see `84-Pure Node Inputs.md`.
pub struct VersionContext<'a> {
    pub render_size: ImageSize,
    pub variables: &'a dyn VariableStore,
    pub image_library: &'a ImageLibrary,
    pub resource_store: &'a ResourceStore,
}

impl<'a> VersionContext<'a> {
    pub fn from(ctx: &'a ExecutionContext<'_>) -> Self {
        Self {
            render_size: ctx.render_size,
            variables: ctx.variables,
            image_library: ctx.image_library,
            resource_store: ctx.resource_store,
        }
    }

    pub fn variable_hash(&self, id: &VariableIdRef) -> u64 {
        let mut hasher = DefaultHasher::new();
        if let Some(named_variable) = self.variables.get(id) {
            hash_value(named_variable.value.value(), &mut hasher);
        }
        hasher.finish()
    }

    /// Hash a `DataSource` value parameter: the literal for `Constant`, the
    /// bound variable's current value for `Variable`. Node-flow sources
    /// (`NodeOutput`, `PingPongRead`, ...) contribute nothing here - they are
    /// versioned via the `inputs` slice / `resource_version`. Use this in
    /// `version()` so a Variable change invalidates the node's cached output. A
    /// node that needs a richer hash for the `Constant` case (e.g. `RtnLoadImage`
    /// hashes the canonicalized path plus its image-library version) can match
    /// the `DataSource` itself instead of going through here.
    pub fn hash_data_source(&self, source: &DataSource, hasher: &mut DefaultHasher) {
        match source {
            DataSource::Constant(value) => hash_value(value, hasher),
            DataSource::Variable(id) => self.variable_hash(id).hash(hasher),
            DataSource::NodeOutput(_)
            | DataSource::PingPongRead { .. }
            | DataSource::FlatColor { .. }
            | DataSource::InputPin { .. } => {}
        }
    }

    pub fn resource_version(&self, id: &ResourceIndex) -> Result<u64> {
        self.resource_store.resource_version(id)
    }

    pub fn image_library_version(&self, canonical_path: &CanonicalizedPath) -> u64 {
        self.image_library.version(canonical_path)
    }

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
