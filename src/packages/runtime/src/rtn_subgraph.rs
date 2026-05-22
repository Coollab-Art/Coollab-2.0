use crate::prelude::*;
use crate::runtime_graph::RuntimeGraph;
use variables::prelude::VariableStore;

/// Runtime materialization of `RtnSubgraphDesc`. Owns one child `RuntimeGraph`
/// (the compiled module's graph) and runs it every frame, packing parent-graph
/// node outputs into the child graph's `input_pins` via `input_pin_sources`.
///
/// Distinct from `RtnSwitcher`: that one selects among multiple subgraphs via
/// a variable; this is the plain linker building block (one subgraph, no
/// selection logic, with explicit per-pin wiring from the parent).
/// See `71-Compiled Module and Linker.md`.
#[derive(Debug)]
pub struct RtnSubgraph {
    label: String,
    subgraph: RuntimeGraph,
    /// For each pin index in the subgraph's `input_pins`, which parent-graph
    /// node feeds it. `RtnSubgraphDesc::input_pin_sources` carries `Option`s
    /// because the linker builds wirings incrementally, but by the time the
    /// desc reaches the runtime every entry must be `Some` (the linker's
    /// `finalize_for_runtime` rewrites unwired pins to magenta `FlatColor`
    /// inside the subgraph, so they no longer need parent-side sources).
    /// `new` validates that invariant and unwraps once, so `execute` doesn't
    /// re-check it every frame.
    input_pin_sources: Vec<RuntimeNodeIndex>,
}

impl RtnSubgraph {
    pub fn new(wgpu: &WgpuContext, desc: &RtnSubgraphDesc) -> Result<Self> {
        let label = desc.label.clone().unwrap_or_else(|| "Subgraph".to_owned());
        let input_pin_sources = desc
            .input_pin_sources
            .iter()
            .enumerate()
            .map(|(pin_index, source)| {
                source.ok_or_else(|| {
                    format!(
                        "Subgraph '{label}' pin {pin_index} is unresolved (finalize_for_runtime should have either wired it or rewritten it to magenta)",
                    )
                })
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(Self {
            label,
            subgraph: RuntimeGraph::new(wgpu, &desc.graph)?,
            input_pin_sources,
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

    fn version(&self, _ctx: &VersionContext) -> Result<NodeVersion> {
        // TODO(Subgraph): hash input pin source versions + subgraph output version to enable caching. (cf same todo in rtn_switcher)
        Ok(NodeVersion::AlwaysChanges)
    }

    fn execute(&mut self, ctx: &mut ExecutionContext) -> Result<RuntimeData> {
        let input_pins: Vec<NodeOutput> = self
            .input_pin_sources
            .iter()
            .enumerate()
            .map(|(pin_index, source_idx)| -> Result<NodeOutput> {
                ctx.node_outputs
                    .get(source_idx.0)
                    .and_then(|slot| slot.as_ref())
                    .cloned()
                    .ok_or_else(|| {
                        format!(
                            "Subgraph pin {pin_index} sourced from N{} has no cached output",
                            source_idx.0
                        )
                        .into()
                    })
            })
            .collect::<Result<Vec<_>>>()?;

        self.subgraph
            .execute(&mut ctx.shared_context_with_input_pins(&input_pins))?;

        self.subgraph
            .output_data()
            .ok_or_else(|| "Subgraph has no output".into())
    }
}
