use crate::prelude::*;
use variables::prelude::VariableStore;

/// Source node exposing one of the graph's `execute(inputs)` values. The
/// runtime pre-fills its cache slot from `inputs[slot]` and skips its
/// `execute` / `version`. See `84-Pure Node Inputs.md`.
#[derive(Debug)]
pub struct RtnGraphInput {
    label: String,
    pub slot: usize,
}

impl RtnGraphInput {
    pub fn new(slot: usize) -> Self {
        Self {
            label: format!("GraphInput({slot})"),
            slot,
        }
    }
}

impl RuntimeNode for RtnGraphInput {
    fn label(&self) -> &str {
        &self.label
    }

    fn kind(&self) -> NodeKind {
        // Execute is never called; Cpu avoids forcing an unnecessary encoder
        // if some future encoder-batching path consults kind() for skipped nodes.
        NodeKind::Cpu
    }

    fn execute(
        &mut self,
        _inputs: &[&VersionedRuntimeData],
        _ctx: &mut ExecutionContext,
    ) -> Result<RuntimeData> {
        Err(format!(
            "RtnGraphInput::execute should never be called (slot {}); the runtime is expected to pre-fill its cache and skip the node.",
            self.slot
        )
        .into())
    }

    fn version(
        &self,
        _inputs: &[&VersionedRuntimeData],
        _ctx: &VersionContext,
    ) -> Result<NodeVersion> {
        Err(format!(
            "RtnGraphInput::version should never be called (slot {}); the runtime is expected to pre-fill its cache and skip the node.",
            self.slot
        )
        .into())
    }

    fn preload(&mut self, _image_library: &mut ImageLibrary) {}
    fn on_before_frame(&mut self, _variables: &mut dyn VariableStore) {}
}
