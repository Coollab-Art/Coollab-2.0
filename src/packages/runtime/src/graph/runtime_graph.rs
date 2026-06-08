use crate::audio::{RtnAudioInput, RtnAudioVolume, RtnFFT, RtnPerChannel};
use crate::prelude::*;
use crate::{
    gpu::rtn_render_pass::RtnRenderPass, gpu::rtn_resize::RtnResizeImage,
    gpu::rtn_uniform_buffer::RtnUniformBuffer, rtn_load_image::RtnLoadImage,
    rtn_subgraph::RtnSubgraph, rtn_switcher::RtnSwitcher,
};
use petgraph::graph::{DiGraph, NodeIndex};
use variables::prelude::VariableStore;

#[derive(Debug)]
pub struct RuntimeGraph {
    graph: DiGraph<Box<dyn RuntimeNode>, ()>,
    /// Precomputed topological execution order (dependencies come first).
    execution_order: Vec<NodeIndex>,
    output_node_index: Option<RuntimeNodeIndex>,
    node_caches: Vec<Option<VersionedRuntimeData>>,
    /// Per-node ordered input nodes (slot N -> `inputs[N]`).
    node_input_nodes: Vec<Vec<RuntimeNodeIndex>>,
    /// `(node_index, signature_slot)` for each `GraphInput` node.
    graph_inputs: Vec<(NodeIndex, usize)>,
    /// O(1) skip check for `GraphInput` nodes in the execute loop.
    is_graph_input: Vec<bool>,
    resource_store: ResourceStore,
}

impl RuntimeGraph {
    /// Infallible counterpart to `new`, used as the initial / reset state.
    pub fn empty() -> Self {
        Self {
            graph: DiGraph::new(),
            execution_order: Vec::new(),
            output_node_index: None,
            node_caches: Vec::new(),
            node_input_nodes: Vec::new(),
            graph_inputs: Vec::new(),
            is_graph_input: Vec::new(),
            resource_store: ResourceStore::new(&[]),
        }
    }

    pub fn new(wgpu: &WgpuContext, desc: &RuntimeGraphDesc) -> Result<Self> {
        let mut graph = DiGraph::new();

        // 1. Add all nodes (order matches RuntimeNodeIndex values: 0, 1, 2, ...)
        for node_desc in &desc.nodes {
            let node = create_runtime_node(wgpu, node_desc)?;
            graph.add_node(node);
        }

        // 2. Add dependency edges (from dependency -> dependent)
        for (index, node_desc) in desc.nodes.iter().enumerate() {
            let to_idx = NodeIndex::new(index);
            for dep in node_desc.nodes_we_depend_on() {
                let from_idx = NodeIndex::new(dep.0);
                graph.add_edge(from_idx, to_idx, ());
            }
        }

        // 3. Topological sort (also detects cycles)
        let execution_order = petgraph::algo::toposort(&graph, None)
            .map_err(|cycle| format!("Cycle detected in RuntimeGraph: {:?}", cycle))?;

        // 4. Per-node ordered input nodes, GraphInput discovery
        let node_input_nodes: Vec<Vec<RuntimeNodeIndex>> =
            desc.nodes.iter().map(|n| n.nodes_we_depend_on()).collect();
        let mut graph_inputs = Vec::new();
        let mut is_graph_input = vec![false; desc.nodes.len()];
        for (i, node_desc) in desc.nodes.iter().enumerate() {
            if let RuntimeNodeDesc::GraphInput { slot } = node_desc {
                graph_inputs.push((NodeIndex::new(i), *slot));
                is_graph_input[i] = true;
            }
        }

        Ok(Self {
            graph,
            execution_order,
            output_node_index: desc.output_node_index,
            node_caches: vec![None; desc.nodes.len()],
            node_input_nodes,
            graph_inputs,
            is_graph_input,
            resource_store: ResourceStore::new(&desc.resources),
        })
    }

    /// Preload resources for all nodes in the graph (including subgraph nodes).
    pub fn preload(&mut self, image_library: &mut ImageLibrary) {
        for &node_idx in &self.execution_order {
            self.graph[node_idx].preload(image_library);
        }
    }

    /// Called once per frame before execute(), propagates to all nodes.
    pub fn on_before_frame(&mut self, variables: &mut dyn VariableStore) {
        for &node_idx in &self.execution_order {
            self.graph[node_idx].on_before_frame(variables);
        }
    }

    fn dependencies(&self, idx: NodeIndex) -> impl Iterator<Item = NodeIndex> + '_ {
        self.graph
            .neighbors_directed(idx, petgraph::Direction::Incoming)
    }

    /// `inputs` are the graph-level inputs supplied by the executor (`RtnSubgraph`
    /// passes its received pins; top-level passes `&[]`). `RtnGraphInput` nodes
    /// pick these up via a pre-fill phase before the toposort runs. See
    /// `84-Pure Node Inputs.md`.
    pub(crate) fn execute(
        &mut self,
        inputs: &[&VersionedRuntimeData],
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        // Phase 1: pre-fill GraphInput cache slots from supplied inputs.
        for &(node_idx, slot) in &self.graph_inputs {
            let supplied = inputs.get(slot).copied().ok_or_else(|| {
                format!(
                    "GraphInput slot {slot} out of bounds (graph received {} inputs)",
                    inputs.len()
                )
            })?;
            self.node_caches[node_idx.index()] = Some(VersionedRuntimeData {
                data: supplied.data.clone(),
                version: supplied.version,
            });
        }

        // Phase 2: toposort execution.
        // Can't write `for &node_idx in &self.execution_order { ... }`: the
        // immutable borrow of the field would last the whole loop, blocking the
        // `&mut self` the body needs. Integer indexing avoids that without
        // cloning the vec — each `self.execution_order[i]` read is a fresh,
        // immediately-released borrow, and `NodeIndex` is `Copy`.
        for i in 0..self.execution_order.len() {
            let node_idx = self.execution_order[i];
            let node_id = RuntimeNodeIndex(node_idx.index());

            // GraphInput nodes have their cache pre-filled above; they don't
            // run through the normal execute/version path.
            if self.is_graph_input[node_id.0] {
                continue;
            }

            // Gather this node's inputs. Shallow Arc-backed clones release the
            // borrow on node_caches before we need `&mut self` below.
            let gathered_owned: Vec<VersionedRuntimeData> = self.node_input_nodes[node_id.0]
                .iter()
                .map(|idx| -> Result<VersionedRuntimeData> {
                    self.node_caches[idx.0].as_ref().cloned().ok_or_else(|| {
                        format!(
                            "N{} has no cached output (toposort invariant violated)",
                            idx.0
                        )
                        .into()
                    })
                })
                .collect::<Result<_>>()?;
            let gathered: Vec<&VersionedRuntimeData> = gathered_owned.iter().collect();

            // Phase 2a: Immutable reads (version check, kind, flush decision)
            let current_version;
            let node_kind;
            let needs_flush;
            {
                let node = self.graph[node_idx].as_ref();
                let version_ctx = VersionContext {
                    variables: shared.variables,
                    render_size: shared.render_size,
                    image_library: shared.image_library,
                    resource_store: &self.resource_store,
                };
                current_version = node.version(&gathered, &version_ctx)?;
                node_kind = node.kind();
                needs_flush = node_kind == NodeKind::Cpu
                    && shared.encoder.is_some()
                    && self
                        .dependencies(node_idx)
                        .any(|dep_idx| self.graph[dep_idx].kind() == NodeKind::Gpu);
            }

            let should_execute = match (&current_version, &self.node_caches[node_id.0]) {
                (_, None) => true,
                (NodeVersion::NeverChanges, Some(_)) => false,
                (NodeVersion::AlwaysChanges, _) => true,
                (NodeVersion::DependsOn(v), Some(cached)) => *v != cached.version,
            };

            if !should_execute {
                continue;
            }

            // Read label before mutable borrow (label() is &self, execute() is &mut self)
            let label = self.graph[node_idx].label().to_owned();

            if needs_flush {
                shared
                    .wgpu
                    .queue
                    .submit([shared.encoder.take().unwrap().finish()]);
            }

            if node_kind == NodeKind::Gpu && shared.encoder.is_none() {
                *shared.encoder = Some(shared.wgpu.device.create_command_encoder(
                    &wgpu::CommandEncoderDescriptor {
                        label: Some("RuntimeGraph encoder"),
                    },
                ));
            }

            // Phase 2b: Mutable access for execution
            let previous_version = self.node_caches[node_id.0]
                .as_ref()
                .map(|c| c.version)
                .unwrap_or(0);

            let node = &mut *self.graph[node_idx];
            let mut ctx = ExecutionContext::new(shared.reborrow(), &mut self.resource_store);

            let data = node
                .execute(&gathered, &mut ctx)
                .map_err(|e| format!("Operation \"{label}\" failed: {e}"))?; // TODO(Runtime) should we really stop the whole execution here? Or just log an error and use dummy data instead? Actually might be ok since errors should be fixed by the user at edition time (pb: what if we have a switcher node and don't realise that one subgraph has been broken (e.g. image not found?) Maybe we should have a way to run through all branches to make sure they all execute successfully)
            let version = match current_version {
                NodeVersion::NeverChanges => 0,
                NodeVersion::DependsOn(v) => v,
                NodeVersion::AlwaysChanges => previous_version + 1,
            };
            self.node_caches[node_id.0] = Some(VersionedRuntimeData { data, version });
        }

        Ok(())
    }

    pub(crate) fn output_data(&self) -> Option<RuntimeData> {
        self.node_caches[self.output_node_index?.0]
            .as_ref()
            .map(|o| o.data.clone())
    }
}

fn create_runtime_node(wgpu: &WgpuContext, desc: &RuntimeNodeDesc) -> Result<Box<dyn RuntimeNode>> {
    Ok(match desc {
        RuntimeNodeDesc::GraphInput { slot } => Box::new(RtnGraphInput::new(*slot)),
        RuntimeNodeDesc::RenderPass(desc) => Box::new(RtnRenderPass::new(wgpu, desc)?),
        RuntimeNodeDesc::LoadImage(desc) => Box::new(RtnLoadImage::new(desc)),
        RuntimeNodeDesc::UniformBuffer(desc) => Box::new(RtnUniformBuffer::new(desc)?),
        RuntimeNodeDesc::ResizeImage(desc) => Box::new(RtnResizeImage::new(desc)),
        RuntimeNodeDesc::Switcher(desc) => Box::new(RtnSwitcher::new(wgpu, desc)?),
        RuntimeNodeDesc::Subgraph(desc) => Box::new(RtnSubgraph::new(wgpu, desc)?),
        RuntimeNodeDesc::AudioInput(desc) => Box::new(RtnAudioInput::new(desc)),
        RuntimeNodeDesc::FFT(desc) => Box::new(RtnFFT::new(desc)),
        RuntimeNodeDesc::AudioVolume(desc) => Box::new(RtnAudioVolume::new(desc)),
        RuntimeNodeDesc::PerChannel(desc) => {
            let inner = create_runtime_node(wgpu, &desc.inner_node)?;
            Box::new(RtnPerChannel::new(desc, inner))
        }
        RuntimeNodeDesc::VideoPlayer(desc) => {
            Box::new(crate::rtn_video_player::RtnVideoPlayer::new(desc))
        }
    })
}
