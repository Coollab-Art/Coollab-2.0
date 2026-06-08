use crate::graph::RuntimeGraph;
use crate::prelude::*;
use variables::prelude::VariableStore;

/// Runtime materialization of `RtnSubgraphDesc`. Owns one child `RuntimeGraph`
/// (the compiled module's graph) and runs it every frame, threading the
/// parent-graph node outputs (gathered by the parent runtime per
/// `input_pin_sources`) into the inner graph as its `inputs`.
///
/// Distinct from `RtnSwitcher`: that one selects among multiple subgraphs via
/// a variable; this is the plain linker building block (one subgraph, no
/// selection logic, with explicit per-pin wiring from the parent).
/// See `71-Compiled Module and Linker.md`.
#[derive(Debug)]
pub struct RtnSubgraph {
    label: String,
    subgraph: RuntimeGraph,
}

impl RtnSubgraph {
    pub fn new(wgpu: &WgpuContext, desc: &RtnSubgraphDesc) -> Result<Self> {
        let label = desc.label.clone().unwrap_or_else(|| "Subgraph".to_owned());
        // Validate up-front that the linker resolved every pin.
        for (pin_index, source) in desc.input_pin_sources.iter().enumerate() {
            if source.is_none() {
                return Err(format!(
                    "Subgraph '{label}' pin {pin_index} is unresolved (finalize_for_runtime should have either wired it or rewritten it to magenta)",
                ).into());
            }
        }
        Ok(Self {
            label,
            subgraph: RuntimeGraph::new(wgpu, &desc.graph)?,
        })
    }
}

impl RuntimeNode for RtnSubgraph {
    fn label(&self) -> &str {
        &self.label
    }

    fn preload(&mut self, image_library: &mut ImageLibrary) {
        self.subgraph.preload(image_library);
    }

    fn on_before_frame(&mut self, variables: &mut dyn VariableStore) {
        self.subgraph.on_before_frame(variables);
    }

    fn kind(&self) -> NodeKind {
        // TODO(NodeKind): a subgraph typically contains both CPU and GPU
        // work, so `Gpu` here is a simplification that may force
        // unnecessary encoder flushes (or skip needed ones). See the
        // "CPU/GPU node distinction needs improvement" section in
        // obsidian-vault/Coollab/CPU Nodes.md.
        NodeKind::Gpu
    }

    fn version(
        &self,
        _inputs: &[&VersionedRuntimeData],
        _ctx: &VersionContext,
    ) -> Result<NodeVersion> {
        // TODO(Subgraph): hash input pin source versions + subgraph output version to enable caching. (cf same todo in rtn_switcher)
        Ok(NodeVersion::AlwaysChanges)
    }

    fn execute(
        &mut self,
        inputs: &[&VersionedRuntimeData],
        ctx: &mut ExecutionContext,
    ) -> Result<RuntimeData> {
        // Pass-through: the inner graph's `RtnGraphInput` source nodes pick
        // these up via the pre-fill phase. See `84-Pure Node Inputs.md`.
        self.subgraph.execute(inputs, &mut ctx.shared_context())?;

        self.subgraph
            .output_data()
            .ok_or_else(|| "Subgraph has no output".into())
    }
}
