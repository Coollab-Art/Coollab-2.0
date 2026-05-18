use crate::execution_context::SharedContext;
use crate::prelude::*;
use crate::rtn_audio_input::RtnAudioInput;
use crate::rtn_fft::RtnFFT;
use crate::rtn_per_channel::RtnPerChannel;
use crate::rtn_volume::RtnVolume;
use crate::version_context::VersionContext;
use crate::{
    gpu::rtn_render_pass::RtnRenderPass, gpu::rtn_resize::RtnResizeToRenderSize,
    gpu::rtn_uniform_buffer::RtnUniformBuffer, rtn_load_image::RtnLoadImage,
    rtn_subgraph::RtnSubgraph, rtn_switcher::RtnSwitcher, runtime_node::RuntimeNode,
};
use petgraph::graph::{DiGraph, NodeIndex};
use variables::prelude::VariableStore;

// TODO(Runtime) make a folder with all the RuntimeGraph stuff, and keep image_exporter and Output out of it

#[derive(Debug)]
pub struct RuntimeGraph {
    graph: DiGraph<Box<dyn RuntimeNode>, ()>,
    /// Precomputed topological execution order (dependencies come first).
    execution_order: Vec<NodeIndex>,
    output_node_index: Option<RuntimeNodeIndex>,
    node_caches: Vec<Option<NodeOutput>>,
    resource_store: ResourceStore,
}

impl RuntimeGraph {
    /// Build an empty graph (no nodes, no resources, no output).
    /// Infallible counterpart to `new`, used as the initial / reset state.
    pub fn empty() -> Self {
        Self {
            graph: DiGraph::new(),
            execution_order: Vec::new(),
            output_node_index: None,
            node_caches: Vec::new(),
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

        Ok(Self {
            graph,
            execution_order,
            output_node_index: desc.output_node_index,
            node_caches: vec![None; desc.nodes.len()],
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
    /// Used by the Switcher to detect scene changes and reset Time/FrameIndex variables.
    pub fn on_before_frame(&mut self, variables: &mut dyn VariableStore) {
        for &node_idx in &self.execution_order {
            self.graph[node_idx].on_before_frame(variables);
        }
    }

    fn dependencies(&self, idx: NodeIndex) -> impl Iterator<Item = NodeIndex> + '_ {
        self.graph
            .neighbors_directed(idx, petgraph::Direction::Incoming)
    }

    /// Execute all nodes in topological order, skipping cached ones
    pub(crate) fn execute(&mut self, shared: &mut SharedContext) -> Result<()> {
        // Can't write `for &node_idx in &self.execution_order { ... }`: the
        // immutable borrow of the field would last the whole loop, blocking the
        // `&mut self` the body needs. Integer indexing avoids that without
        // cloning the vec — each `self.execution_order[i]` read is a fresh,
        // immediately-released borrow, and `NodeIndex` is `Copy`.
        for i in 0..self.execution_order.len() {
            let node_idx = self.execution_order[i];
            let node_id = RuntimeNodeIndex(node_idx.index());

            // Phase 1: Immutable reads (version check, kind, flush decision)
            let current_version;
            let node_kind;
            let needs_flush;
            {
                let node = self.graph[node_idx].as_ref();
                let version_ctx = VersionContext {
                    variables: shared.variables,
                    node_outputs: &self.node_caches,
                    render_size: shared.render_size,
                    image_library: shared.image_library,
                    resource_store: &self.resource_store,
                    input_pins: shared.input_pins,
                };
                current_version = node.version(&version_ctx)?;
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

            // Phase 2: Mutable access for execution
            let previous_version = self.node_caches[node_id.0]
                .as_ref()
                .map(|c| c.version)
                .unwrap_or(0);

            let node = &mut *self.graph[node_idx];
            let mut ctx = ExecutionContext::new(
                shared.reborrow(),
                &mut self.node_caches,
                &mut self.resource_store,
            );

            let data = node
                .execute(&mut ctx)
                .map_err(|e| format!("Operation \"{label}\" failed: {e}"))?; // TODO(Runtime) should we really stop the whole execution here? Or just log an error and use dummy data instead? Actually might be ok since errors should be fixed by the user at edition time (pb: what if we have a switcher node and don't realise that one subgraph has been broken (e.g. image not found?) Maybe we should have a way to run through all branches to make sure they all execute successfully)
            let version = match current_version {
                NodeVersion::NeverChanges => 0,
                NodeVersion::DependsOn(v) => v,
                NodeVersion::AlwaysChanges => previous_version + 1,
            };
            self.node_caches[node_id.0] = Some(NodeOutput { data, version });
        }

        Ok(())
    }

    /// Returns the output node's data after execution, if the graph has an output node.
    pub(crate) fn output_data(&self) -> Option<RuntimeData> {
        self.node_caches[self.output_node_index?.0]
            .as_ref()
            .map(|o| o.data.clone())
    }
}

fn create_runtime_node(wgpu: &WgpuContext, desc: &RuntimeNodeDesc) -> Result<Box<dyn RuntimeNode>> {
    Ok(match desc {
        RuntimeNodeDesc::RenderPass(desc) => Box::new(RtnRenderPass::new(wgpu, desc)?),
        RuntimeNodeDesc::LoadImage(desc) => Box::new(RtnLoadImage::new(desc)),
        RuntimeNodeDesc::UniformBuffer(desc) => Box::new(RtnUniformBuffer::new(desc)?),
        RuntimeNodeDesc::ResizeToRenderSize(desc) => Box::new(RtnResizeToRenderSize::new(desc)),
        RuntimeNodeDesc::Switcher(desc) => Box::new(RtnSwitcher::new(wgpu, desc)?),
        RuntimeNodeDesc::Subgraph(desc) => Box::new(RtnSubgraph::new(wgpu, desc)?),
        RuntimeNodeDesc::AudioInput(desc) => Box::new(RtnAudioInput::new(desc)),
        RuntimeNodeDesc::FFT(desc) => Box::new(RtnFFT::new(desc)),
        RuntimeNodeDesc::Volume(desc) => Box::new(RtnVolume::new(desc)),
        RuntimeNodeDesc::PerChannel(desc) => {
            let inner = create_runtime_node(wgpu, &desc.inner_node)?;
            Box::new(RtnPerChannel::new(desc, inner))
        }
        RuntimeNodeDesc::VideoPlayer(desc) => {
            Box::new(crate::rtn_video_player::RtnVideoPlayer::new(desc))
        }
    })
}
