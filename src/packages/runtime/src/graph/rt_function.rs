use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::TexturePool;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
use crate::operations::OpVideoPlayer;
use crate::operations::{
    OpFFT, OpFrameHistoryRead, OpGenerateGlyphAtlas, OpMathExpression, OpParseFont, OpPerChannel,
    OpSwitcher, OpTextTemplate, OpUniformBuffer,
};
use crate::prelude::*;
use petgraph::graph::{DiGraph, NodeIndex};
use std::collections::HashMap;
#[cfg(target_arch = "wasm32")]
use utils::unsupported_in_browser;
use variables::prelude::{Blackboard, VariableStore};

/// The runtime's live, executable form of an `RtFunctionDesc`: a graph of
/// operations (executed + cached in topological order) plus a pool of sources
/// (resolved on reference). Every operation is visited each frame in one
/// forward pass - nothing is pulled from the output, so an operation nobody
/// reads still executes whenever its version changes. Conditional work lives in
/// a gated container's own function. See `85-IrGraph and OpList.md`.
#[derive(Debug)]
pub struct RtFunction {
    graph: DiGraph<Box<dyn Operation>, ()>,
    /// Precomputed topological execution order (dependencies come first).
    execution_order: Vec<NodeIndex>,
    /// Per-operation cached outputs, indexed by `OpIndex` (== graph node index).
    /// `Arc` so the per-frame gather clones a pointer, not the outputs.
    op_caches: Vec<Option<Arc<VersionedOutputs>>>,
    /// Per-operation upstream operations it depends on (gathered before execute).
    op_inputs: Vec<Vec<OpIndex>>,
    /// Resolved-on-reference pool, indexed by `SourceIndex`.
    sources: Vec<Source>,
    output: Option<OutputPinRef>,
    frame_histories: FrameHistoryStore,
}

impl RtFunction {
    pub fn new(gpu: &GpuDevice, desc: &RtFunctionDesc) -> Result<Self> {
        let mut graph = DiGraph::new();

        // 1. Add operations (graph node index == OpIndex == position in `operations`).
        for operation_desc in &desc.operations {
            graph.add_node(build_operation(gpu, operation_desc)?);
        }

        // 2. Dependency edges (producer -> consumer).
        let op_inputs: Vec<Vec<OpIndex>> = desc
            .operations
            .iter()
            .map(|op| op.input_operations())
            .collect();
        for (consumer, deps) in op_inputs.iter().enumerate() {
            for dep in deps {
                graph.add_edge(NodeIndex::new(dep.0), NodeIndex::new(consumer), ());
            }
        }

        // 3. Topological sort (also detects cycles).
        let execution_order = petgraph::algo::toposort(&graph, None)
            .map_err(|cycle| internal_error!("Cycle detected in RtFunction: {cycle:?}"))?;

        let mut function = Self {
            graph,
            execution_order,
            op_caches: vec![None; desc.operations.len()],
            op_inputs,
            sources: desc.sources.clone(),
            output: desc.output,
            frame_histories: FrameHistoryStore::default(),
        };
        function.warm_up(gpu, desc)?;
        Ok(function)
    }

    /// Runs every op that only creates a device object - a shader module, a
    /// pipeline, a layout, a sampler - from constants alone, so the first
    /// render finds them in `op_caches` and the shader compiles (100 ms+ for
    /// a big graph, seconds through DX12's compiler) happen where `new` is
    /// called: on a worker, for the editor. Creating a device object has no
    /// side effect, so running it early is safe; nothing else runs (the
    /// vault's `Graph Warm-Up.md`, `217-Instantiation Off the UI Thread.md`).
    fn warm_up(&mut self, gpu: &GpuDevice, desc: &RtFunctionDesc) -> Result<()> {
        // In execution order, so an op's inputs are classified before it.
        let mut constant = vec![false; desc.operations.len()];
        for &node_idx in &self.execution_order {
            let operation = &desc.operations[node_idx.index()];
            constant[node_idx.index()] = creates_device_object_only(operation)
                && operation.inputs().iter().all(|from| match from {
                    OutputPinRef::Operation { op, .. } => constant[op.0],
                    OutputPinRef::Source(source) => {
                        matches!(desc.sources[source.0], Source::Constant(_))
                    }
                });
        }
        if !constant.iter().any(|&constant| constant) {
            return Ok(());
        }

        // These ops read none of what a frame provides, so the context they
        // run in is empty: no variables, no render size, fresh pools that
        // stay empty.
        let no_variables = Blackboard::default();
        let mut encoder = None;
        let mut texture_pool = TexturePool::default();
        let mut flat_colors = FlatColorLibrary::default();
        let mut mipmap_generator = MipmapGenerator::default();
        let mut blitter_cache = BlitterCache::default();
        let mut shared = SharedContext {
            gpu,
            variables: &no_variables,
            render_size: None,
            encoder: &mut encoder,
            texture_pool: &mut texture_pool,
            flat_colors: &mut flat_colors,
            mipmap_generator: &mut mipmap_generator,
            blitter_cache: &mut blitter_cache,
            audio_capture: None,
            files_root: None,
        };
        for i in 0..self.execution_order.len() {
            let node_idx = self.execution_order[i];
            if constant[node_idx.index()] {
                self.execute_op(node_idx, &[], &mut shared)?;
            }
        }
        // Opened for the Gpu-kind ops, with nothing recorded in it.
        if let Some(encoder) = encoder {
            gpu.submit(encoder)?;
        }
        Ok(())
    }

    pub fn on_before_frame(&mut self, variables: &mut dyn VariableStore) {
        for &node_idx in &self.execution_order {
            let operation = &mut self.graph[node_idx];
            operation.on_before_frame(variables);
            for function in operation.live_functions_mut() {
                function.on_before_frame(variables);
            }
        }
    }

    /// Every operation's current warnings, nested functions' included.
    pub fn collect_warnings(&self, warnings: &mut Vec<Error>) {
        for &node_idx in &self.execution_order {
            let operation = &self.graph[node_idx];
            operation.collect_warnings(warnings);
            for function in operation.live_functions() {
                function.collect_warnings(warnings);
            }
        }
    }

    fn dependencies(&self, idx: NodeIndex) -> impl Iterator<Item = NodeIndex> + '_ {
        self.graph
            .neighbors_directed(idx, petgraph::Direction::Incoming)
    }

    /// `inputs` are this sequence's external inputs, read by `GraphInput` sources
    /// (the top-level sequence passes `&[]`; a `PerChannel` decorator passes the
    /// channel buffer; a `Switcher` passes `&[]` since scenes are generators).
    pub(crate) fn execute(
        &mut self,
        inputs: &[&VersionedData],
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        for i in 0..self.execution_order.len() {
            self.execute_op(self.execution_order[i], inputs, shared)?;
        }
        Ok(())
    }

    /// One op of [`Self::execute`]: runs it if its version moved since its
    /// cached output, which its upstream ops must already have.
    fn execute_op(
        &mut self,
        node_idx: NodeIndex,
        inputs: &[&VersionedData],
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        let op_index = OpIndex(node_idx.index());
        {
            // Gather this op's upstream operation outputs (owned Arc clones
            // release the borrow on op_caches before the &mut self phases below).
            let mut operation_outputs: HashMap<OpIndex, Arc<VersionedOutputs>> = HashMap::new();
            for dep in &self.op_inputs[op_index.0] {
                let cached = self.op_caches[dep.0]
                    .as_ref()
                    .cloned()
                    .with_internal_context(|| {
                        format!(
                            "operation {dep:?} has no cached output (toposort invariant violated)"
                        )
                    })?;
                operation_outputs.insert(*dep, cached);
            }
            let op_inputs = OpInputs {
                operation_outputs: &operation_outputs,
                sources: &self.sources,
                graph_inputs: inputs,
            };

            // Phase 2a: immutable reads (version check, kind, flush decision).
            let current_version;
            let node_kind;
            let needs_flush;
            {
                let node = self.graph[node_idx].as_ref();
                let resolve_ctx = ResolveContext {
                    variables: shared.variables,
                    render_size: shared.render_size,
                    frame_histories: &self.frame_histories,
                    inputs: op_inputs,
                };
                current_version = node.version(&resolve_ctx)?;
                node_kind = node.kind();
                needs_flush = node_kind == OpKind::Cpu
                    && shared.encoder.is_some()
                    && self
                        .dependencies(node_idx)
                        .any(|dep_idx| self.graph[dep_idx].kind() == OpKind::Gpu);
            }

            let should_execute = match (&current_version, &self.op_caches[op_index.0]) {
                (_, None) => true,
                (OpVersion::NeverChanges, Some(_)) => false,
                (OpVersion::AlwaysChanges, _) => true,
                (OpVersion::DependsOn(v), Some(cached)) => *v != cached.version,
            };
            if !should_execute {
                return Ok(());
            }

            let label = self.graph[node_idx].label().to_owned();

            if needs_flush && let Some(encoder) = shared.encoder.take() {
                shared.gpu.submit(encoder)?;
            }
            if node_kind == OpKind::Gpu && shared.encoder.is_none() {
                *shared.encoder = Some(shared.gpu.device.create_command_encoder(
                    &wgpu::CommandEncoderDescriptor {
                        label: Some("RtFunction encoder"),
                    },
                ));
            }

            // Phase 2b: mutable execution.
            let previous_version = self.op_caches[op_index.0]
                .as_ref()
                .map(|c| c.version)
                .unwrap_or(0);

            let node = &mut *self.graph[node_idx];
            let mut ctx = GpuContext::new(shared.reborrow(), &mut self.frame_histories, op_inputs);

            let outputs = node
                .execute(&mut ctx)
                .with_context(|| format!("Operation \"{label}\" failed"))?;
            let version = match current_version {
                OpVersion::NeverChanges => 0,
                OpVersion::DependsOn(v) => v,
                OpVersion::AlwaysChanges => previous_version + 1,
            };
            self.op_caches[op_index.0] = Some(Arc::new(VersionedOutputs { outputs, version }));
        }
        Ok(())
    }

    pub(crate) fn output_data(&self) -> Option<Data> {
        match self.output? {
            OutputPinRef::Operation { op, output } => self.op_caches[op.0]
                .as_ref()
                .and_then(|o| o.outputs.get(output).cloned()),
            // A sequence's output is always an operation; a bare source output is degenerate.
            OutputPinRef::Source(_) => None,
        }
    }
}

fn build_operation(gpu: &GpuDevice, desc: &OperationDesc) -> Result<Box<dyn Operation>> {
    Ok(match desc {
        OperationDesc::RenderPass(desc) => Box::new(desc.as_ref().clone()),
        OperationDesc::ComputePass(desc) => Box::new(desc.as_ref().clone()),
        OperationDesc::FrameHistoryRead(desc) => Box::new(OpFrameHistoryRead::new(gpu, desc)?),
        OperationDesc::FrameHistoryWrite(desc) => Box::new(desc.clone()),
        OperationDesc::ShaderModule(desc) => Box::new(desc.clone()),
        OperationDesc::BindGroupLayout(desc) => Box::new(desc.clone()),
        OperationDesc::BindGroup(desc) => Box::new(desc.clone()),
        OperationDesc::Sampler(desc) => Box::new(desc.clone()),
        OperationDesc::RenderPipeline(desc) => Box::new(desc.clone()),
        OperationDesc::ComputePipeline(desc) => Box::new(desc.clone()),
        OperationDesc::FlatColorImage(desc) => Box::new(desc.clone()),
        OperationDesc::LoadFile(desc) => Box::new(desc.clone()),
        OperationDesc::EmbeddedFile(desc) => Box::new(desc.clone()),
        OperationDesc::DecodeImage(desc) => Box::new(desc.clone()),
        OperationDesc::VertexBuffer(desc) => Box::new(desc.clone()),
        OperationDesc::IndexBuffer(desc) => Box::new(desc.clone()),
        OperationDesc::UniformBuffer(desc) => Box::new(OpUniformBuffer::new(desc)),
        OperationDesc::MathExpression(desc) => Box::new(OpMathExpression::new(desc)?),
        OperationDesc::FloatToText(desc) => Box::new(desc.clone()),
        OperationDesc::TextTemplate(desc) => Box::new(OpTextTemplate::new(desc)?),
        OperationDesc::ParseFont(desc) => Box::new(OpParseFont::new(desc)),
        OperationDesc::ParseString(desc) => Box::new(desc.clone()),
        OperationDesc::PlainTextToRichText(desc) => Box::new(desc.clone()),
        OperationDesc::MarkdownToRichText(desc) => Box::new(desc.clone()),
        OperationDesc::AnimateTextFall(desc) => Box::new(desc.clone()),
        OperationDesc::AnimateTextRotate(desc) => Box::new(desc.clone()),
        OperationDesc::AnimateTextScale(desc) => Box::new(desc.clone()),
        OperationDesc::ShapeText(desc) => Box::new(desc.clone()),
        OperationDesc::GenerateGlyphAtlas(desc) => Box::new(OpGenerateGlyphAtlas::new(desc)),
        OperationDesc::TextMesher(desc) => Box::new(desc.clone()),
        OperationDesc::ResizeImage(desc) => Box::new(desc.clone()),
        OperationDesc::ImageSize(desc) => Box::new(desc.clone()),
        OperationDesc::ImageSizeComponent(desc) => Box::new(desc.clone()),
        OperationDesc::ImageSizeFromComponents(desc) => Box::new(desc.clone()),
        OperationDesc::MultiChannelBufferToImage(desc) => Box::new(desc.clone()),
        OperationDesc::Convert(desc) => Box::new(desc.clone()),
        OperationDesc::ConvertTimeToFloat(desc) => Box::new(desc.clone()),
        OperationDesc::ConvertFloatToInt(desc) => Box::new(desc.clone()),
        OperationDesc::OrbitCamera(desc) => Box::new(desc.clone()),
        OperationDesc::UninitializedDepth(desc) => Box::new(desc.clone()),
        OperationDesc::UninitializedImage(desc) => Box::new(desc.clone()),
        OperationDesc::ColorAttachment(desc) => Box::new(desc.clone()),
        OperationDesc::DepthStencilAttachment(desc) => Box::new(desc.clone()),
        OperationDesc::Switcher(desc) => Box::new(OpSwitcher::new(gpu, desc)?),
        OperationDesc::AudioInput(desc) => Box::new(desc.clone()),
        OperationDesc::Fft(desc) => Box::new(OpFFT::new(desc)),
        OperationDesc::AudioVolume(desc) => Box::new(desc.clone()),
        OperationDesc::PerChannel(desc) => Box::new(OpPerChannel::new(gpu, desc)?),
        #[cfg(all(feature = "video", not(target_arch = "wasm32")))]
        OperationDesc::VideoPlayer(desc) => Box::new(OpVideoPlayer::new(desc)),
        #[cfg(all(not(feature = "video"), not(target_arch = "wasm32")))]
        OperationDesc::VideoPlayer(_) => {
            let error = utils::unsupported_error!(
                "Video playback is disabled for now - we're working on it and it will come back in a future version."
            );
            return Err(if cfg!(debug_assertions) {
                error.fix("dev: rebuild with `--features video` to turn it back on")
            } else {
                error
            });
        }
        #[cfg(target_arch = "wasm32")]
        OperationDesc::VideoPlayer(_) => return Err(unsupported_in_browser!("Video playback")),
    })
}

/// Whether the op does nothing but create a GPU object from its inputs: what
/// [`RtFunction::warm_up`] may run early. Every other op reads a frame's
/// state, allocates from the pools or has a side effect.
fn creates_device_object_only(desc: &OperationDesc) -> bool {
    match desc {
        OperationDesc::ShaderModule(_)
        | OperationDesc::BindGroupLayout(_)
        | OperationDesc::Sampler(_)
        | OperationDesc::RenderPipeline(_)
        | OperationDesc::ComputePipeline(_) => true,
        OperationDesc::RenderPass(_)
        | OperationDesc::ComputePass(_)
        | OperationDesc::FrameHistoryRead(_)
        | OperationDesc::FrameHistoryWrite(_)
        | OperationDesc::BindGroup(_)
        | OperationDesc::FlatColorImage(_)
        | OperationDesc::UninitializedDepth(_)
        | OperationDesc::UninitializedImage(_)
        | OperationDesc::LoadFile(_)
        | OperationDesc::EmbeddedFile(_)
        | OperationDesc::DecodeImage(_)
        | OperationDesc::VertexBuffer(_)
        | OperationDesc::IndexBuffer(_)
        | OperationDesc::UniformBuffer(_)
        | OperationDesc::ColorAttachment(_)
        | OperationDesc::DepthStencilAttachment(_)
        | OperationDesc::MathExpression(_)
        | OperationDesc::FloatToText(_)
        | OperationDesc::TextTemplate(_)
        | OperationDesc::ParseFont(_)
        | OperationDesc::ParseString(_)
        | OperationDesc::PlainTextToRichText(_)
        | OperationDesc::MarkdownToRichText(_)
        | OperationDesc::AnimateTextFall(_)
        | OperationDesc::AnimateTextRotate(_)
        | OperationDesc::AnimateTextScale(_)
        | OperationDesc::ShapeText(_)
        | OperationDesc::GenerateGlyphAtlas(_)
        | OperationDesc::TextMesher(_)
        | OperationDesc::ResizeImage(_)
        | OperationDesc::ImageSize(_)
        | OperationDesc::ImageSizeComponent(_)
        | OperationDesc::ImageSizeFromComponents(_)
        | OperationDesc::MultiChannelBufferToImage(_)
        | OperationDesc::Convert(_)
        | OperationDesc::ConvertTimeToFloat(_)
        | OperationDesc::ConvertFloatToInt(_)
        | OperationDesc::Switcher(_)
        | OperationDesc::OrbitCamera(_)
        | OperationDesc::AudioInput(_)
        | OperationDesc::Fft(_)
        | OperationDesc::AudioVolume(_)
        | OperationDesc::PerChannel(_)
        | OperationDesc::VideoPlayer(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;
    use crate::operations::{OpShaderModuleDesc, ShaderLanguage, ShaderStage};

    fn shader_module_desc(code: &str) -> RtFunctionDesc {
        RtFunctionDesc {
            operations: vec![OperationDesc::ShaderModule(OpShaderModuleDesc {
                label: None,
                code: code.to_owned(),
                language: ShaderLanguage::Wgsl,
                stage: ShaderStage::Fragment,
                entry_point: "main".to_owned(),
            })],
            sources: vec![],
            output: None,
            variables: vec![],
        }
    }

    #[test]
    fn a_constant_shader_module_is_built_by_new() {
        let runtime = Runtime::new_headless().unwrap();
        let function = RtFunction::new(
            runtime.gpu(),
            &shader_module_desc("@fragment fn main() -> @location(0) vec4f { return vec4f(1.0); }"),
        )
        .unwrap();
        assert!(function.op_caches[0].is_some());
    }

    #[test]
    fn a_shader_the_gpu_rejects_fails_simulate_on_a_worker_thread() {
        let runtime = Runtime::new_headless().unwrap();
        let handle = runtime.handle();
        let desc = shader_module_desc("this is not WGSL");
        let simulated = std::thread::spawn(move || handle.simulate(&desc))
            .join()
            .unwrap();
        assert!(simulated.is_err());
    }
}
