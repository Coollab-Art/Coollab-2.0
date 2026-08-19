use crate::graph::gpu_context::OpInputs;
use crate::operations::{
    OpFFT, OpFrameHistoryRead, OpLoadImage, OpMakeRenderPipeline, OpMakeShader,
    OpPerChannel, OpRenderSize, OpResizeImage, OpSwitcher, OpUniformBuffer,
    OpVideoPlayer, OpLoadFont, OpShapeText, OpGenerateGlyphAtlas, OpExtractGlyphAtlasImage, OpRenderText, OpPlainTextToRichText, OpMarkdownToRichText, OpAnimateTextFall,
};
use crate::prelude::*;
use petgraph::graph::{DiGraph, NodeIndex};
use std::collections::HashMap;
use variables::prelude::VariableStore;

/// The runtime's live, executable form of an `OpSequenceDesc`: a graph of
/// operations (executed + cached in topological order) plus a pool of sources
/// (resolved on reference). See `85-IrGraph and OpList.md`.
#[derive(Debug)]
pub struct OpSequence {
    graph: DiGraph<Box<dyn Operation>, ()>,
    /// Precomputed topological execution order (dependencies come first).
    execution_order: Vec<NodeIndex>,
    /// Per-operation cached output, indexed by `OpIndex` (== graph node index).
    op_caches: Vec<Option<VersionedData>>,
    /// Per-operation upstream operations it depends on (gathered before execute).
    op_inputs: Vec<Vec<OpIndex>>,
    /// Resolved-on-reference pool, indexed by `SourceIndex`.
    sources: Vec<Source>,
    output: Option<OutputPinRef>,
    frame_histories: FrameHistoryStore,
}

impl OpSequence {
    /// Infallible counterpart to `new`, used as the initial / reset state.
    pub fn empty() -> Self {
        Self {
            graph: DiGraph::new(),
            execution_order: Vec::new(),
            op_caches: Vec::new(),
            op_inputs: Vec::new(),
            sources: Vec::new(),
            output: None,
            frame_histories: FrameHistoryStore::default(),
        }
    }

    pub fn new(wgpu: &WgpuContext, desc: &OpSequenceDesc) -> Result<Self> {
        let mut graph = DiGraph::new();

        // 1. Add operations (graph node index == OpIndex == position in `operations`).
        for operation_desc in &desc.operations {
            graph.add_node(build_operation(wgpu, operation_desc)?);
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
            .map_err(|cycle| format!("Cycle detected in OpSequence: {cycle:?}"))?;

        Ok(Self {
            graph,
            execution_order,
            op_caches: vec![None; desc.operations.len()],
            op_inputs,
            sources: desc.sources.clone(),
            output: desc.output,
            frame_histories: FrameHistoryStore::default(),
        })
    }

    pub fn preload(&mut self, ctx: &mut PreloadContext) {
        // Nothing has executed yet, so an op's only inputs are this sequence's
        // source pool (no operation outputs, no graph inputs).
        let no_operation_outputs = HashMap::new();
        for &node_idx in &self.execution_order {
            let inputs = OpInputs {
                operation_outputs: &no_operation_outputs,
                sources: &self.sources,
                graph_inputs: &[],
            };
            self.graph[node_idx].preload(&mut ctx.with_inputs(inputs));
        }
    }

    pub fn on_before_frame(&mut self, variables: &mut dyn VariableStore) {
        for &node_idx in &self.execution_order {
            self.graph[node_idx].on_before_frame(variables);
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
            let node_idx = self.execution_order[i];
            let op_index = OpIndex(node_idx.index());

            // Gather this op's upstream operation outputs (owned clones release
            // the borrow on op_caches before the &mut self phases below).
            let mut operation_outputs: HashMap<OpIndex, VersionedData> = HashMap::new();
            for dep in &self.op_inputs[op_index.0] {
                let cached = self.op_caches[dep.0].as_ref().cloned().ok_or_else(|| {
                    format!("operation {dep:?} has no cached output (toposort invariant violated)")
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
                    image_library: shared.image_library,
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
                continue;
            }

            let label = self.graph[node_idx].label().to_owned();

            if needs_flush {
                shared
                    .wgpu
                    .queue
                    .submit([shared.encoder.take().unwrap().finish()]);
            }
            if node_kind == OpKind::Gpu && shared.encoder.is_none() {
                *shared.encoder = Some(shared.wgpu.device.create_command_encoder(
                    &wgpu::CommandEncoderDescriptor {
                        label: Some("OpSequence encoder"),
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

            let data = node
                .execute(&mut ctx)
                .map_err(|e| format!("Operation \"{label}\" failed: {e}"))?;
            let version = match current_version {
                OpVersion::NeverChanges => 0,
                OpVersion::DependsOn(v) => v,
                OpVersion::AlwaysChanges => previous_version + 1,
            };
            self.op_caches[op_index.0] = Some(VersionedData { data, version });
        }

        Ok(())
    }

    pub(crate) fn output_data(&self) -> Option<Data> {
        match self.output? {
            OutputPinRef::Operation { op, .. } => {
                self.op_caches[op.0].as_ref().map(|o| o.data.clone())
            }
            // A sequence's output is always an operation; a bare source output is degenerate.
            OutputPinRef::Source(_) => None,
        }
    }
}

fn build_operation(wgpu: &WgpuContext, desc: &OperationDesc) -> Result<Box<dyn Operation>> {
    Ok(match desc {
        OperationDesc::RenderPass(desc) => Box::new(desc.as_ref().clone()),
        OperationDesc::FrameHistoryRead(desc) => Box::new(OpFrameHistoryRead::new(wgpu, desc)?),
        OperationDesc::FrameHistoryWrite(desc) => Box::new(desc.clone()),
        OperationDesc::MakeShader(desc) => Box::new(OpMakeShader::new(desc)),
        OperationDesc::MakeRenderPipeline(desc) => Box::new(OpMakeRenderPipeline::new(wgpu, desc)?),
        OperationDesc::FlatColor(desc) => Box::new(desc.clone()),
        OperationDesc::LoadImage(desc) => Box::new(OpLoadImage::new(desc)),
        OperationDesc::UniformBuffer(desc) => Box::new(OpUniformBuffer::new(desc)),
        OperationDesc::RenderSize(desc) => Box::new(OpRenderSize::new(desc)?),
        OperationDesc::ResizeImage(desc) => Box::new(OpResizeImage::new(desc)),
        OperationDesc::Convert(desc) => Box::new(desc.clone()),
        OperationDesc::Switcher(desc) => Box::new(OpSwitcher::new(wgpu, desc)?),
        OperationDesc::AudioInput(desc) => Box::new(desc.clone()),
        OperationDesc::Fft(desc) => Box::new(OpFFT::new(desc)),
        OperationDesc::AudioVolume(desc) => Box::new(desc.clone()),
        OperationDesc::PerChannel(desc) => Box::new(OpPerChannel::new(wgpu, desc)?),
        OperationDesc::VideoPlayer(desc) => Box::new(OpVideoPlayer::new(desc)),
        OperationDesc::LoadFont(desc) => Box::new(OpLoadFont::new(desc)),
        OperationDesc::PlainTextToRichText(desc) => Box::new(OpPlainTextToRichText::new(desc)),
        OperationDesc::MarkdownToRichText(desc) => Box::new(OpMarkdownToRichText::new(desc)),
        OperationDesc::AnimateTextFall(desc) => Box::new(OpAnimateTextFall::new(desc)),
        OperationDesc::AnimateTextRotate(desc) => Box::new(OpAnimateTextRotate::new(desc)),
        OperationDesc::AnimateTextScale(desc) => Box::new(OpAnimateTextScale::new(desc)),
        OperationDesc::ShapeText(desc) => Box::new(OpShapeText::new(desc)),
        OperationDesc::GenerateGlyphAtlas(desc) => Box::new(OpGenerateGlyphAtlas::new(desc)),
        OperationDesc::ExtractGlyphAtlasImage(desc) => Box::new(OpExtractGlyphAtlasImage::new(desc)),
        OperationDesc::RenderText(desc) => Box::new(OpRenderText::new(desc)),
    })
}
