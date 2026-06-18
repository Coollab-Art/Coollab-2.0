use crate::graph::gpu_context::OpInputs;
use crate::prelude::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use values::prelude::hash_value;
use variables::prelude::{VariableIdRef, VariableStore};

/// Ambient state + this operation's resolved inputs, passed to
/// `Operation::version`. A pure op hashes its pins via `version_from_inputs`;
/// an impure op adds extra state on top (e.g. `LoadImage` folds the
/// image-library version). See `85-IrGraph and OpList.md` and
/// `98-Pure Operations and Derived Versioning.md`.
pub struct ResolveContext<'a> {
    pub render_size: ImageSize,
    pub variables: &'a dyn VariableStore,
    pub image_library: &'a ImageLibrary,
    pub resource_store: &'a ResourceStore,
    pub inputs: OpInputs<'a>,
}

impl<'a> ResolveContext<'a> {
    /// Borrow the ambient + input state out of a `GpuContext` (e.g. for an op
    /// that recomputes versions mid-execute).
    pub fn from(ctx: &'a crate::graph::GpuContext<'_>) -> Self {
        Self {
            render_size: ctx.render_size,
            variables: ctx.variables,
            image_library: ctx.image_library,
            resource_store: ctx.resource_store,
            inputs: ctx.inputs,
        }
    }

    pub fn variable_hash(&self, id: &VariableIdRef) -> u64 {
        let mut hasher = DefaultHasher::new();
        if let Some(named_variable) = self.variables.get(id) {
            hash_value(named_variable.value.value(), &mut hasher);
        }
        hasher.finish()
    }

    /// Hash an input pin's contribution to its consumer's version: the producer
    /// operation's output version, or the source's current value / resource
    /// version. Use this in `version()` so an upstream change invalidates the
    /// cached output.
    pub fn hash_input(&self, from: OutputPinRef, hasher: &mut DefaultHasher) -> Result<()> {
        match from {
            OutputPinRef::Operation { op, .. } => {
                self.inputs.operation_output(op)?.version.hash(hasher);
            }
            OutputPinRef::Source(index) => match self.inputs.source(index)? {
                Source::Constant(value) => hash_value(&value, hasher),
                Source::Variable(id) => self.variable_hash(&id).hash(hasher),
                Source::TimeField { id, .. } => self.variable_hash(&id).hash(hasher),
                Source::RenderSize => self.render_size.hash(hasher),
                Source::Date => {} // TODO(Runtime) Date source not produced yet
                Source::PingPongRead { resource_index } => {
                    self.resource_version(&resource_index)?.hash(hasher)
                }
                Source::GraphInput { slot } => self.inputs.graph_input(slot)?.version.hash(hasher),
            },
        }
        Ok(())
    }

    /// Hash every input pin's contribution into `hasher` - the reusable core for
    /// any op whose version depends on its inputs. Extend-style ops (e.g.
    /// `LoadImage`) call this, then fold their external dependency into the same
    /// hasher.
    pub fn hash_inputs(&self, inputs: &[OutputPinRef], hasher: &mut DefaultHasher) -> Result<()> {
        for &from in inputs {
            self.hash_input(from, hasher)?;
        }
        Ok(())
    }

    /// `DependsOn` a hash of all input pins - the entire `version()` of a pure op
    /// (output is fully determined by its inputs; static config is baked into the
    /// op's identity and never changes). See `98-Pure Operations and Derived Versioning.md`.
    pub fn version_from_inputs(&self, inputs: &[OutputPinRef]) -> Result<OpVersion> {
        let mut hasher = DefaultHasher::new();
        self.hash_inputs(inputs, &mut hasher)?;
        Ok(OpVersion::DependsOn(hasher.finish()))
    }

    pub fn resource_version(&self, id: &ResourceIndex) -> Result<u64> {
        self.resource_store.resource_version(id)
    }

    pub fn image_library_version(&self, canonical_path: &CanonicalizedPath) -> u64 {
        self.image_library.version(canonical_path)
    }
}
