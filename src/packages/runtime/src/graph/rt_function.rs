use crate::gpu::frame_encoder::STAGING_CHUNK_SIZE;
use crate::graph::key_pass::{KeyContext, Leaf, key_kind, op_key};
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
use crate::operations::OpVideoPlayer;
use crate::operations::{
    OpFrameHistoryRead, OpMathExpression, OpParseFont, OpPerChannel, OpSwitcher, OpTextTemplate,
    OpUniformBuffer,
};
use crate::prelude::*;
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(target_arch = "wasm32")]
use utils::unsupported_in_browser;
use variables::prelude::{Blackboard, VariableStore};
use wgpu::util::StagingBelt;

/// What instantiating a function needs: the device it builds for, the store
/// its warm-up publishes into, and the files root a relative path reads
/// under.
pub(crate) struct InstantiationContext<'a> {
    pub gpu: &'a GpuDevice,
    pub store: &'a CacheStore,
    pub files_root: Option<&'a Path>,
}

/// The runtime's live, executable form of an `RtFunctionDesc`. A pull
/// computes every reachable op's key, then runs, in index order, the ones
/// whose output is not at hand - operands come before their consumers,
/// which `new` verifies. An output a later pull can reuse is published in
/// the `CacheStore`, where any pull of any simulation finds it by key; the
/// others are dropped after their last reader. An op nobody reaches from the
/// output or a sink never runs. See `85-IrGraph and OpList.md`,
/// `graph/key_pass.rs`, `218-Keys and Pull Execution.md` and `219-Cache Store.md`.
#[derive(Debug)]
pub struct RtFunction {
    desc: Arc<RtFunctionDesc>,
    /// Indexed by `OpIndex`, like `desc.operations`.
    ops: Vec<Box<dyn Operation>>,
    /// This instance among all the runtime's: what a file read with no
    /// content hash keys itself on (`KeyKind::UnhashedFile`).
    instance: u64,
    /// Each op's configuration key, computed once.
    config_keys: Vec<Key>,
    /// Each `Source::Constant`'s key, computed once; `None` for other sources.
    constant_keys: Vec<Option<Key>>,
    plan: ExecutionPlan,
    /// The last outputs of the output op and of the sinks: what
    /// `output_data` reads, and what tells a sink its effect - writing this
    /// simulation's ring - already happened for its key, which no other
    /// simulation's entry can say.
    root_outputs: Vec<Option<Arc<KeyedOutputs>>>,
    /// This pull's outputs that are not kept past it, held until their last
    /// reader ran.
    transients: HashMap<OpIndex, Arc<KeyedOutputs>>,
    /// This pull's keys; `None` for an op that is unreachable, or that the
    /// warm-up left cold.
    keys: Vec<Option<Key>>,
    /// The last pull's keys: an output is published only when its key is
    /// the same as last pull's, since a key that changes every pull is never
    /// asked for again.
    previous_keys: Vec<Option<Key>>,
    /// The ops that ran in the last pull, or in the warm-up before the first,
    /// in index order.
    // TODO(Runtime) A debug window listing them is the viewer `Debug Option.md`
    // wants for the executor, built the first time someone needs to see it.
    executed: Vec<OpIndex>,
    frame_histories: FrameHistoryStore,
}

/// What `RtFunction::new` derives from the desc, so a pull only reads it:
/// which ops a pull may run, which outputs may outlive it, and when the
/// others are dropped. The runtime computes it rather than trusting the
/// desc: a wrong answer here frees a texture something still reads.
#[derive(Debug)]
struct ExecutionPlan {
    /// The output or a sink depends on the op.
    reachable: Vec<bool>,
    /// The output op, or a sink.
    is_root: Vec<bool>,
    /// The op's output may be kept in the store: the function's output, or
    /// one a consumer re-reads while it stays valid. Never a sink
    /// (`219-Cache Store.md`).
    publishes: Vec<bool>,
    /// The consumer with the highest index: after it ran, an unpublished
    /// output is dropped and its memory free for the next op.
    last_reader: Vec<Option<OpIndex>>,
    /// The op reads a file, or is downstream of one that does: its result
    /// can fail for a reason that comes and goes - a missing file, in a
    /// scene not shown - so a warm-up failure is left for the frame that
    /// needs it.
    reads_files: Vec<bool>,
}

impl RtFunction {
    pub(crate) fn new(context: &InstantiationContext, desc: Arc<RtFunctionDesc>) -> Result<Self> {
        static NEXT_INSTANCE: AtomicU64 = AtomicU64::new(0);
        verify_operand_order(&desc)?;
        let ops = desc
            .operations
            .iter()
            .map(|operation| build_operation(context, operation))
            .collect::<Result<Vec<_>>>()?;
        let config_keys = desc.operations.iter().map(Key::of).collect();
        let constant_keys = desc
            .sources
            .iter()
            .map(|source| match source {
                Source::Constant(value) => Some(Key::of(value)),
                Source::Variable(_)
                | Source::RenderSize
                | Source::Date
                | Source::GraphInput { .. } => None,
            })
            .collect();
        let mut function = Self {
            plan: ExecutionPlan::new(&desc),
            instance: NEXT_INSTANCE.fetch_add(1, Ordering::Relaxed),
            root_outputs: vec![None; desc.operations.len()],
            transients: HashMap::new(),
            keys: vec![None; desc.operations.len()],
            previous_keys: vec![None; desc.operations.len()],
            executed: Vec::new(),
            desc,
            ops,
            config_keys,
            constant_keys,
            frame_histories: FrameHistoryStore::default(),
        };
        function.warm_up(context)?;
        Ok(function)
    }

    /// Runs the ops of constant inputs (`is_warmable`) whose output is kept,
    /// published or a root, and not already in the store, with the operands
    /// they need. The first render finds them done, and the slow ones (a
    /// shader compile, 100 ms+ for a big graph and seconds through DX12's
    /// compiler, a file read, an image decode) happen where `new` is called:
    /// on a worker, for the editor. What another simulation already
    /// published is not run again. See the vault's `Graph Warm-Up.md`,
    /// `217-Instantiation Off the UI Thread.md` and `219-Cache Store.md`.
    fn warm_up(&mut self, context: &InstantiationContext) -> Result<()> {
        // An `Arc` clone, to read the desc while the loop mutates `self`.
        let desc = self.desc.clone();
        let warmable = warmable_ops(&desc);
        if !warmable.iter().any(|&warmable| warmable) {
            return Ok(());
        }
        // These ops read nothing a frame provides: no variables, no render
        // size.
        let no_variables = Blackboard::default();
        let gpu = context.gpu;
        let store = context.store;
        let mut frame = FrameEncoder::new(
            gpu.clone(),
            StagingBelt::new(gpu.device.clone(), STAGING_CHUNK_SIZE),
            store.clone(),
        );
        let mut shared = SharedContext {
            gpu,
            pull: PullId::default(),
            variables: &no_variables,
            render_size: None,
            frame: &mut frame,
            store,
            audio_capture: None,
            files_root: context.files_root,
        };
        let warmed = (|| {
            for (index, operation) in desc.operations.iter().enumerate() {
                if warmable[index] && self.plan.reachable[index] {
                    let key = op_key(OpIndex(index), operation, &self.key_context(&[], &shared))?;
                    self.keys[index] = Some(key);
                }
            }
            let runs = self.ops_to_run(
                |op| self.plan.publishes[op.0] || self.plan.is_root[op.0],
                store,
            );
            for (index, &runs) in runs.iter().enumerate() {
                let (Some(key), true) = (self.keys[index], runs) else {
                    continue;
                };
                // An operand whose warm-up failed was left cold: so is this.
                if desc.operations[index]
                    .input_operations()
                    .iter()
                    .any(|operand| self.keys[operand.0].is_none())
                {
                    self.keys[index] = None;
                    continue;
                }
                match self.execute_op(OpIndex(index), key, &[], &mut shared) {
                    // Without the held-still check: a warmed op's inputs are
                    // constants, so its key cannot move.
                    Ok(outputs) if self.plan.publishes[index] => {
                        shared.frame.publish_on_submit(outputs);
                    }
                    Ok(_) => {}
                    // Left cold: the frame that needs it runs it, and reports it.
                    Err(_) if self.plan.reads_files[index] => self.keys[index] = None,
                    Err(error) => return Err(error),
                }
            }
            Ok(())
        })();
        self.transients.clear();
        self.keys.fill(None);
        let flushed = frame.flush();
        warmed?;
        flushed
    }

    pub fn on_before_frame(&mut self, variables: &mut dyn VariableStore) {
        for operation in &mut self.ops {
            operation.on_before_frame(variables);
            for function in operation.live_functions_mut() {
                function.on_before_frame(variables);
            }
        }
    }

    /// Every operation's current warnings, nested functions' included.
    pub fn collect_warnings(&self, warnings: &mut Vec<Error>) {
        for operation in &self.ops {
            operation.collect_warnings(warnings);
            for function in operation.live_functions() {
                function.collect_warnings(warnings);
            }
        }
    }

    /// One pull: computes every reachable op's key, then runs the ops whose
    /// output is not at hand, in index order. `arguments` are what the
    /// function was called with, read by its `GraphInput` sources (the
    /// top-level function passes `&[]`; a `PerChannel` passes the channel
    /// buffer; a transition its two images and the progress).
    pub(crate) fn execute(
        &mut self,
        arguments: &[KeyedData],
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        self.executed.clear();
        std::mem::swap(&mut self.keys, &mut self.previous_keys);
        self.keys.fill(None);
        // An `Arc` clone, to read the desc while the loop mutates `self`.
        let desc = self.desc.clone();
        for (index, operation) in desc.operations.iter().enumerate() {
            if !self.plan.reachable[index] {
                continue;
            }
            let key = op_key(
                OpIndex(index),
                operation,
                &self.key_context(arguments, shared),
            )
            .with_context(|| format!("Operation \"{}\" failed", self.ops[index].label()))?;
            self.keys[index] = Some(key);
            if !self.plan.publishes[index] {
                continue;
            }
            if self.plan.is_root[index] {
                let root = OpIndex(index);
                match shared.store.get(key) {
                    Some(published) => self.adopt_published_root(root, published),
                    None => self.publish_root_once_stable(root, key, shared.frame),
                }
            } else {
                // What this simulation uses stays in the store, read this
                // pull or not: an op upstream of a hit is never asked for.
                shared.store.touch(key);
            }
        }

        let runs = self.ops_to_run(|op| self.plan.is_root[op.0], shared.store);
        let result = (|| {
            for (index, &runs) in runs.iter().enumerate() {
                let (Some(key), true) = (self.keys[index], runs) else {
                    continue;
                };
                let op = OpIndex(index);
                let outputs = self.execute_op(op, key, arguments, shared)?;
                // Kept for later pulls only when its key held still: one
                // that changes every pull would fill the store with outputs
                // nobody asks for again.
                if self.plan.publishes[index] && self.previous_keys[index] == Some(key) {
                    shared.frame.publish_on_submit(outputs);
                }
                for operand in desc.operations[index].input_operations() {
                    if self.plan.last_reader[operand.0] == Some(op) {
                        self.transients.remove(&operand);
                    }
                }
            }
            Ok(())
        })();
        // What a reader that did not run left behind.
        self.transients.clear();
        result
    }

    /// Takes what another simulation, or this function's instance before a
    /// recompile, published under the root's key.
    fn adopt_published_root(&mut self, root: OpIndex, published: Arc<KeyedOutputs>) {
        let own = &mut self.root_outputs[root.0];
        if own
            .as_ref()
            .is_none_or(|outputs| outputs.key != published.key)
        {
            *own = Some(published);
        }
    }

    /// Publishes the root's own output once its key held still: a root
    /// does not run while its output is at hand, so its execution alone
    /// would never publish it.
    fn publish_root_once_stable(&self, root: OpIndex, key: Key, frame: &mut FrameEncoder) {
        if let Some(own) = &self.root_outputs[root.0]
            && own.key == key
            && self.previous_keys[root.0] == Some(key)
        {
            frame.publish_on_submit(own.clone());
        }
    }

    /// Which ops run: a `wanted` op whose output is not at hand, then each
    /// operand of something that runs whose output is not at hand either.
    /// A consumer comes after its operands, so one walk back from the end
    /// decides it; an output at hand cuts its whole upstream.
    fn ops_to_run(&self, wanted: impl Fn(OpIndex) -> bool, store: &CacheStore) -> Vec<bool> {
        let mut runs = vec![false; self.desc.operations.len()];
        for index in (0..self.desc.operations.len()).rev() {
            let Some(key) = self.keys[index] else {
                continue;
            };
            let op = OpIndex(index);
            if wanted(op) && !self.has_output(op, key, store) {
                runs[index] = true;
            }
            if !runs[index] {
                continue;
            }
            for operand in self.desc.operations[index].input_operations() {
                if let Some(operand_key) = self.keys[operand.0]
                    && !self.has_output(operand, operand_key, store)
                {
                    runs[operand.0] = true;
                }
            }
        }
        runs
    }

    /// Whether `op`'s output under `key` is at hand: a root's last output, or
    /// a published entry of the store.
    fn has_output(&self, op: OpIndex, key: Key, store: &CacheStore) -> bool {
        self.root_outputs[op.0]
            .as_ref()
            .is_some_and(|outputs| outputs.key == key)
            || (self.plan.publishes[op.0] && store.get(key).is_some())
    }

    fn key_context<'a>(
        &'a self,
        arguments: &'a [KeyedData],
        shared: &'a SharedContext<'_>,
    ) -> KeyContext<'a> {
        KeyContext {
            inputs: OpInputs {
                transients: &self.transients,
                root_outputs: &self.root_outputs,
                store: shared.store,
                keys: &self.keys,
                sources: &self.desc.sources,
                constant_keys: &self.constant_keys,
                arguments,
            },
            config_keys: &self.config_keys,
            instance: self.instance,
            pull: shared.pull,
            variables: shared.variables,
            render_size: shared.render_size,
            audio_capture: shared.audio_capture,
            files_root: shared.files_root,
        }
    }

    /// Runs one op and keeps its outputs under `key` - as the function's
    /// root, or as a transient until its last reader - and returns them, for
    /// the caller to publish. Its operands' outputs must be at hand.
    fn execute_op(
        &mut self,
        op: OpIndex,
        key: Key,
        arguments: &[KeyedData],
        shared: &mut SharedContext<'_>,
    ) -> Result<Arc<KeyedOutputs>> {
        let outputs = {
            // Field by field rather than through `key_context`: the op itself
            // is borrowed mutably alongside.
            let inputs = OpInputs {
                transients: &self.transients,
                root_outputs: &self.root_outputs,
                store: shared.store,
                keys: &self.keys,
                sources: &self.desc.sources,
                constant_keys: &self.constant_keys,
                arguments,
            };
            let operation = &mut *self.ops[op.0];
            let mut ctx =
                GpuContext::new(shared.reborrow(), &mut self.frame_histories, inputs, key);
            operation
                .execute(&mut ctx)
                .with_context(|| format!("Operation \"{}\" failed", operation.label()))?
        };
        let outputs = Arc::new(KeyedOutputs { key, outputs });
        if self.plan.is_root[op.0] {
            self.root_outputs[op.0] = Some(outputs.clone());
        } else {
            // Read from here this pull even when it is published: the store
            // may not take it.
            self.transients.insert(op, outputs.clone());
        }
        self.executed.push(op);
        Ok(outputs)
    }

    pub(crate) fn output_data(&self) -> Option<Data> {
        match self.desc.output? {
            OutputPinRef::Operation { op, output } => self.root_outputs[op.0]
                .as_ref()
                .and_then(|outputs| outputs.outputs.get(output).cloned()),
            // A sequence's output is always an operation; a bare source output is degenerate.
            OutputPinRef::Source(_) => None,
        }
    }

    /// The key the output was produced under.
    pub(crate) fn output_key(&self) -> Option<Key> {
        match self.desc.output? {
            OutputPinRef::Operation { op, .. } => {
                self.root_outputs[op.0].as_ref().map(|outputs| outputs.key)
            }
            OutputPinRef::Source(_) => None,
        }
    }

    /// The output with its key, as one value to pass to another function.
    pub(crate) fn keyed_output(&self) -> Option<KeyedData> {
        Some(KeyedData {
            key: self.output_key()?,
            data: self.output_data()?,
        })
    }

    #[cfg(test)]
    pub(crate) fn executed_ops(&self) -> &[OpIndex] {
        &self.executed
    }

    pub(crate) fn desc(&self) -> &Arc<RtFunctionDesc> {
        &self.desc
    }
}

/// The ops instantiation may run: warmable kinds whose inputs are all
/// constants or other such ops. In index order, so an op's inputs are
/// classified before it.
fn warmable_ops(desc: &RtFunctionDesc) -> Vec<bool> {
    let mut warmable = vec![false; desc.operations.len()];
    for (index, operation) in desc.operations.iter().enumerate() {
        warmable[index] = operation.is_warmable()
            && operation.inputs().iter().all(|from| match from {
                OutputPinRef::Operation { op, .. } => warmable[op.0],
                OutputPinRef::Source(source) => {
                    matches!(desc.sources[source.0], Source::Constant(_))
                }
            });
    }
    warmable
}

impl ExecutionPlan {
    fn new(desc: &RtFunctionDesc) -> Self {
        let count = desc.operations.len();
        let mut is_root: Vec<bool> = desc.operations.iter().map(OperationDesc::is_sink).collect();
        if let Some(OutputPinRef::Operation { op, .. }) = desc.output {
            is_root[op.0] = true;
        }
        let reachable = reachable_ops(desc, &is_root);
        // In index order, so an op's operands are done before it.
        let mut leaves: Vec<HashSet<Leaf>> = Vec::with_capacity(count);
        for operation in &desc.operations {
            let mut own: HashSet<Leaf> = key_kind(operation).leaf().into_iter().collect();
            for from in operation.inputs() {
                match from {
                    OutputPinRef::Operation { op, .. } => own.extend(leaves[op.0].iter().cloned()),
                    OutputPinRef::Source(source) => {
                        own.extend(source_leaf(&desc.sources[source.0]))
                    }
                }
            }
            leaves.push(own);
        }
        let mut consumers: Vec<Vec<OpIndex>> = vec![Vec::new(); count];
        for (index, operation) in desc.operations.iter().enumerate() {
            if reachable[index] {
                for operand in operation.input_operations() {
                    consumers[operand.0].push(OpIndex(index));
                }
            }
        }
        let publishes = (0..count)
            .map(|index| {
                reachable[index]
                    && !desc.operations[index].is_sink()
                    // A key unique to its pull is never asked for again.
                    && !leaves[index].contains(&Leaf::Pull)
                    && (is_root[index]
                        || consumers[index]
                            .iter()
                            .any(|consumer| !leaves[consumer.0].is_subset(&leaves[index])))
            })
            .collect();
        let last_reader = consumers
            .iter()
            .map(|consumers| {
                consumers
                    .iter()
                    .map(|consumer| consumer.0)
                    .max()
                    .map(OpIndex)
            })
            .collect();
        // In index order, so an op's operands are done before it.
        let mut reads_files = vec![false; count];
        for (index, operation) in desc.operations.iter().enumerate() {
            reads_files[index] = matches!(operation, OperationDesc::LoadFile(_))
                || operation
                    .input_operations()
                    .iter()
                    .any(|operand| reads_files[operand.0]);
        }
        Self {
            reachable,
            is_root,
            publishes,
            last_reader,
            reads_files,
        }
    }
}

fn source_leaf(source: &Source) -> Option<Leaf> {
    match source {
        Source::Constant(_) => None,
        Source::Variable(id) => Some(Leaf::Variable(id.clone())),
        Source::RenderSize => Some(Leaf::RenderSize),
        Source::GraphInput { slot } => Some(Leaf::Argument(*slot)),
        // TODO(Runtime) Date source not produced yet.
        Source::Date => None,
    }
}

/// Every operand must come before its consumer, and every index must be in
/// range: what codegen guarantees (`RtFunctionDesc::add_operation`) and the
/// executor relies on, so a violation is a compiler bug.
fn verify_operand_order(desc: &RtFunctionDesc) -> Result<()> {
    let verify = |from: OutputPinRef, consumer: usize| match from {
        OutputPinRef::Operation { op, .. } if op.0 >= consumer => Err(internal_error!(
            "operation {consumer} reads operation {}, which comes after it (compiler bug)",
            op.0
        )),
        OutputPinRef::Source(source) if source.0 >= desc.sources.len() => Err(internal_error!(
            "operation {consumer} reads source {}, which does not exist (compiler bug)",
            source.0
        )),
        OutputPinRef::Operation { .. } | OutputPinRef::Source(_) => Ok(()),
    };
    for (consumer, operation) in desc.operations.iter().enumerate() {
        for from in operation.inputs() {
            verify(from, consumer)?;
        }
    }
    if let Some(output) = desc.output {
        verify(output, desc.operations.len())?;
    }
    Ok(())
}

/// Which ops a root depends on: the ones a pull may run.
fn reachable_ops(desc: &RtFunctionDesc, is_root: &[bool]) -> Vec<bool> {
    let mut reachable = is_root.to_vec();
    // Operands come before consumers, so a reverse walk marks every
    // dependency before passing it.
    for index in (0..desc.operations.len()).rev() {
        if reachable[index] {
            for operand in desc.operations[index].input_operations() {
                reachable[operand.0] = true;
            }
        }
    }
    reachable
}

fn build_operation(
    context: &InstantiationContext,
    desc: &OperationDesc,
) -> Result<Box<dyn Operation>> {
    Ok(match desc {
        OperationDesc::RenderPass(desc) => Box::new(desc.as_ref().clone()),
        OperationDesc::ComputePass(desc) => Box::new(desc.as_ref().clone()),
        OperationDesc::FrameHistoryRead(desc) => Box::new(OpFrameHistoryRead::new(context, desc)?),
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
        OperationDesc::GenerateGlyphAtlas(desc) => Box::new(desc.clone()),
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
        OperationDesc::Switcher(desc) => Box::new(OpSwitcher::new(context, desc)?),
        OperationDesc::AudioInput(desc) => Box::new(desc.clone()),
        OperationDesc::Fft(desc) => Box::new(desc.clone()),
        OperationDesc::AudioVolume(desc) => Box::new(desc.clone()),
        OperationDesc::PerChannel(desc) => Box::new(OpPerChannel::new(context, desc)?),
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

#[cfg(test)]
mod tests {
    use super::*;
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
            output: Some(output_of(0)),
            variables: vec![],
        }
    }

    /// A function of its own, against a store of its own.
    fn function(runtime: &Runtime, desc: RtFunctionDesc) -> Result<RtFunction> {
        RtFunction::new(
            &InstantiationContext {
                gpu: runtime.gpu(),
                store: &CacheStore::default(),
                files_root: None,
            },
            Arc::new(desc),
        )
    }

    #[test]
    fn a_constant_shader_module_is_built_by_new() {
        let runtime = Runtime::new_headless().unwrap();
        let function = function(
            &runtime,
            shader_module_desc("@fragment fn main() -> @location(0) vec4f { return vec4f(1.0); }"),
        )
        .unwrap();
        assert_eq!(function.executed_ops(), [OpIndex(0)]);
    }

    #[test]
    fn a_shader_the_gpu_rejects_fails_instantiate_on_a_worker_thread() {
        let runtime = Runtime::new_headless().unwrap();
        let handle = runtime.handle();
        let desc = shader_module_desc("this is not WGSL");
        let instantiated = std::thread::spawn(move || handle.instantiate(Arc::new(desc)))
            .join()
            .unwrap();
        assert!(instantiated.is_err());
    }
    use crate::operations::input_pin::InputPin;
    use crate::operations::{
        OpAudioVolumeDesc, OpDecodeImageDesc, OpFlatColorImageDesc, OpImageSizeDesc,
        OpLoadFileDesc, OpSwitcherDesc,
    };
    use crate::{Runtime, Simulation, register_system_variables};
    use std::time::Duration;
    use values::prelude::*;
    use variables::prelude::*;

    fn constant(sources: &mut Vec<Source>, value: Value) -> OutputPinRef {
        sources.push(Source::Constant(value));
        OutputPinRef::Source(SourceIndex(sources.len() - 1))
    }

    fn output_of(op: usize) -> OutputPinRef {
        OutputPinRef::Operation {
            op: OpIndex(op),
            output: 0,
        }
    }

    fn red() -> Value {
        Value::Color(ColorValue {
            r: 1.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        })
    }

    fn size() -> ImageSize {
        ImageSize::new(4, 4).unwrap()
    }

    fn flat_color(color: OutputPinRef, size: OutputPinRef) -> OperationDesc {
        OperationDesc::FlatColorImage(OpFlatColorImageDesc {
            label: None,
            color: InputPin::new(color),
            size: InputPin::new(size),
        })
    }

    /// Steps and renders one frame; the ops that ran.
    fn frame(
        runtime: &mut Runtime,
        simulation: &mut Simulation,
        blackboard: &mut Blackboard,
    ) -> Vec<OpIndex> {
        simulation
            .step_by(blackboard, Duration::from_millis(16))
            .unwrap();
        runtime
            .render(simulation, blackboard, size())
            .unwrap()
            .unwrap();
        simulation.function.executed_ops().to_vec()
    }

    fn blackboard() -> Blackboard {
        let mut blackboard = Blackboard::default();
        register_system_variables(&mut blackboard);
        blackboard
    }

    #[test]
    fn a_constant_graph_runs_at_instantiation_and_never_again() {
        let mut sources = Vec::new();
        let color = constant(&mut sources, red());
        let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
        let desc = RtFunctionDesc {
            operations: vec![flat_color(color, size)],
            sources,
            output: Some(output_of(0)),
            variables: vec![],
        };
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime.instantiate(Arc::new(desc)).unwrap();
        assert_eq!(simulation.function.executed_ops(), [OpIndex(0)]);
        let mut blackboard = blackboard();
        assert_eq!(frame(&mut runtime, &mut simulation, &mut blackboard), []);
        assert_eq!(frame(&mut runtime, &mut simulation, &mut blackboard), []);
    }

    /// `0` constant, `1` its size, `2` a color read from a variable at that
    /// size: `1` is warmed and published (`2` depends on the variable, which
    /// `1` does not), `0` is not (its only reader `1` re-runs only when `0`
    /// changes), and `2`, the output, is.
    fn constant_size_variable_color() -> RtFunctionDesc {
        let mut sources = Vec::new();
        let color = constant(&mut sources, red());
        let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
        sources.push(Source::Variable(VariableId("tint".to_owned())));
        let tint = OutputPinRef::Source(SourceIndex(sources.len() - 1));
        RtFunctionDesc {
            operations: vec![
                flat_color(color, size),
                OperationDesc::ImageSize(OpImageSizeDesc {
                    label: None,
                    image: InputPin::new(output_of(0)),
                }),
                flat_color(tint, output_of(1)),
            ],
            sources,
            output: Some(output_of(2)),
            variables: vec![],
        }
    }

    #[test]
    fn an_output_is_published_when_a_reader_depends_on_more_than_it() {
        let runtime = Runtime::new_headless().unwrap();
        let function = function(&runtime, constant_size_variable_color()).unwrap();
        assert_eq!(function.plan.publishes, [false, true, true]);
    }

    #[test]
    fn an_output_whose_readers_depend_on_nothing_more_stays_transient() {
        let mut sources = Vec::new();
        sources.push(Source::Variable(VariableId("tint".to_owned())));
        let tint = OutputPinRef::Source(SourceIndex(0));
        let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
        let color = constant(&mut sources, red());
        let desc = RtFunctionDesc {
            operations: vec![
                flat_color(tint, size),
                OperationDesc::ImageSize(OpImageSizeDesc {
                    label: None,
                    image: InputPin::new(output_of(0)),
                }),
                flat_color(color, output_of(1)),
            ],
            sources,
            output: Some(output_of(2)),
            variables: vec![],
        };
        let runtime = Runtime::new_headless().unwrap();
        let function = function(&runtime, desc).unwrap();
        assert_eq!(function.plan.publishes, [false, false, true]);
    }

    /// The store is the runtime's: a second simulation of the same desc finds
    /// what the first warmed.
    #[test]
    fn a_second_simulation_of_a_desc_warms_nothing() {
        let runtime = Runtime::new_headless().unwrap();
        let first = runtime
            .instantiate(Arc::new(constant_size_variable_color()))
            .unwrap();
        assert_eq!(first.function.executed_ops(), [OpIndex(0), OpIndex(1)]);
        let second = runtime
            .instantiate(Arc::new(constant_size_variable_color()))
            .unwrap();
        assert_eq!(second.function.executed_ops(), []);
    }

    /// The output is published once its key held still, so a recompile of
    /// the same code, or another simulation of it, reuses it.
    #[test]
    fn a_recompiled_function_runs_nothing_once_its_output_held_still() {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut blackboard = blackboard();
        blackboard.register(
            VariableId("tint".to_owned()),
            NamedVariable {
                name: "tint".to_owned(),
                value: ValueWithMetadata::Color(
                    ColorValue {
                        r: 0.0,
                        g: 1.0,
                        b: 0.0,
                        a: 1.0,
                    },
                    ColorMetadata::default(),
                ),
            },
        );
        let mut first = runtime
            .instantiate(Arc::new(constant_size_variable_color()))
            .unwrap();
        assert_eq!(
            frame(&mut runtime, &mut first, &mut blackboard),
            [OpIndex(2)]
        );
        assert_eq!(frame(&mut runtime, &mut first, &mut blackboard), []);
        let mut recompiled = runtime
            .instantiate(Arc::new(constant_size_variable_color()))
            .unwrap();
        assert_eq!(frame(&mut runtime, &mut recompiled, &mut blackboard), []);
    }

    #[test]
    fn a_variable_change_reruns_only_its_consumers() {
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime
            .instantiate(Arc::new(constant_size_variable_color()))
            .unwrap();
        let mut blackboard = blackboard();
        blackboard.register(
            VariableId("tint".to_owned()),
            NamedVariable {
                name: "tint".to_owned(),
                value: ValueWithMetadata::Color(
                    ColorValue {
                        r: 0.0,
                        g: 1.0,
                        b: 0.0,
                        a: 1.0,
                    },
                    ColorMetadata::default(),
                ),
            },
        );
        assert_eq!(
            frame(&mut runtime, &mut simulation, &mut blackboard),
            [OpIndex(2)]
        );
        let ValueWithMetadata::Color(tint, _) = &mut blackboard
            .get_mut(VariableIdRef::new("tint"))
            .unwrap()
            .value
        else {
            panic!("the tint is a color");
        };
        tint.b = 1.0;
        assert_eq!(
            frame(&mut runtime, &mut simulation, &mut blackboard),
            [OpIndex(2)]
        );
    }

    /// Scene 1 loads a file that does not exist: were it pulled, the render
    /// would fail.
    #[test]
    fn an_unselected_switcher_scene_never_executes() {
        let scene_0 = {
            let mut sources = Vec::new();
            let color = constant(&mut sources, red());
            let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
            RtFunctionDesc {
                operations: vec![flat_color(color, size)],
                sources,
                output: Some(output_of(0)),
                variables: vec![],
            }
        };
        let scene_1 = {
            let mut sources = Vec::new();
            let path = constant(
                &mut sources,
                Value::Path(PathValue::new("/this/file/does/not/exist.png")),
            );
            RtFunctionDesc {
                operations: vec![
                    OperationDesc::LoadFile(OpLoadFileDesc {
                        label: None,
                        path: InputPin::new(path),
                        is_hot_reloaded: false,
                        content_hash: None,
                    }),
                    OperationDesc::DecodeImage(OpDecodeImageDesc {
                        label: None,
                        data: InputPin::new(output_of(0)),
                    }),
                ],
                sources,
                output: Some(output_of(1)),
                variables: vec![],
            }
        };
        let mut sources = Vec::new();
        let active = constant(&mut sources, Value::Int(IntValue(0)));
        let reset = constant(&mut sources, Value::Bool(BoolValue(false)));
        let desc = RtFunctionDesc {
            operations: vec![OperationDesc::Switcher(OpSwitcherDesc {
                label: None,
                active_scene: InputPin::new(active),
                reset_time_on_scene_change: InputPin::new(reset),
                scenes: vec![scene_0, scene_1],
                transition: None,
            })],
            sources,
            output: Some(output_of(0)),
            variables: vec![],
        };
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime.instantiate(Arc::new(desc)).unwrap();
        let mut blackboard = blackboard();
        frame(&mut runtime, &mut simulation, &mut blackboard);
        frame(&mut runtime, &mut simulation, &mut blackboard);
    }

    /// This crate's manifest, read with `content_hash`.
    fn load_manifest(content_hash: Option<u64>) -> Arc<RtFunctionDesc> {
        let mut sources = Vec::new();
        let path = constant(
            &mut sources,
            Value::Path(PathValue::new(
                Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"),
            )),
        );
        Arc::new(RtFunctionDesc {
            operations: vec![OperationDesc::LoadFile(OpLoadFileDesc {
                label: None,
                path: InputPin::new(path),
                is_hot_reloaded: false,
                content_hash,
            })],
            sources,
            output: Some(output_of(0)),
            variables: vec![],
        })
    }

    #[test]
    fn a_hashed_file_is_read_once_for_every_instance_and_again_when_its_hash_changes() {
        let runtime = Runtime::new_headless().unwrap();
        let warmed = |desc| {
            runtime
                .instantiate(desc)
                .unwrap()
                .function
                .executed_ops()
                .to_vec()
        };
        assert_eq!(warmed(load_manifest(Some(1))), [OpIndex(0)]);
        assert_eq!(warmed(load_manifest(Some(1))), []);
        assert_eq!(warmed(load_manifest(Some(2))), [OpIndex(0)]);
        assert_eq!(warmed(load_manifest(None)), [OpIndex(0)]);
        assert_eq!(warmed(load_manifest(None)), [OpIndex(0)]);
    }

    #[test]
    fn a_forward_operand_reference_is_refused() {
        let mut sources = Vec::new();
        let color = constant(&mut sources, red());
        let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
        let desc = RtFunctionDesc {
            operations: vec![
                OperationDesc::ImageSize(OpImageSizeDesc {
                    label: None,
                    image: InputPin::new(output_of(1)),
                }),
                flat_color(color, size),
            ],
            sources,
            output: Some(output_of(0)),
            variables: vec![],
        };
        let runtime = Runtime::new_headless().unwrap();
        assert!(function(&runtime, desc).is_err());
    }

    /// What `OpPerChannel` relies on: a function called with another
    /// argument recomputes, and with the same one again does nothing.
    #[test]
    fn a_call_with_another_argument_recomputes() {
        let desc = RtFunctionDesc {
            operations: vec![OperationDesc::AudioVolume(OpAudioVolumeDesc {
                label: None,
                audio: InputPin::new(OutputPinRef::Source(SourceIndex(0))),
            })],
            sources: vec![Source::GraphInput { slot: 0 }],
            output: Some(output_of(0)),
            variables: vec![],
        };
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let mut function = RtFunction::new(
            &InstantiationContext {
                gpu: runtime.gpu(),
                store: &store,
                files_root: None,
            },
            Arc::new(desc),
        )
        .unwrap();
        let no_variables = Blackboard::default();
        let mut frame = FrameEncoder::new(
            runtime.gpu().clone(),
            StagingBelt::new(runtime.gpu().device.clone(), STAGING_CHUNK_SIZE),
            store.clone(),
        );
        let mut shared = SharedContext {
            gpu: runtime.gpu(),
            pull: PullId(1),
            variables: &no_variables,
            render_size: None,
            frame: &mut frame,
            store: &store,
            audio_capture: None,
            files_root: None,
        };
        let argument = |samples: Vec<f32>, key: u64| KeyedData {
            key: Key::of(&key),
            data: Data::Buffer(Arc::new(samples)),
        };
        function
            .execute(&[argument(vec![0.5; 8], 1)], &mut shared)
            .unwrap();
        assert_eq!(function.executed_ops(), [OpIndex(0)]);
        function
            .execute(&[argument(vec![0.25; 8], 2)], &mut shared)
            .unwrap();
        assert_eq!(function.executed_ops(), [OpIndex(0)]);
        let Some(Data::Value(Value::Float(FloatValue(volume)))) = function.output_data() else {
            panic!("a volume is a float");
        };
        assert!((volume - 0.25).abs() < 1e-6);
        function
            .execute(&[argument(vec![0.25; 8], 2)], &mut shared)
            .unwrap();
        assert_eq!(function.executed_ops(), []);
    }
}
