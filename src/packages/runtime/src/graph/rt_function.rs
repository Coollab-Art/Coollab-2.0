use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::TexturePool;
use crate::graph::key_pass::{KeyContext, is_sink, op_key};
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
use crate::operations::OpVideoPlayer;
use crate::operations::{
    OpFFT, OpFrameHistoryRead, OpGenerateGlyphAtlas, OpMathExpression, OpParseFont, OpPerChannel,
    OpSwitcher, OpTextTemplate, OpUniformBuffer,
};
use crate::prelude::*;
#[cfg(target_arch = "wasm32")]
use utils::unsupported_in_browser;
use variables::prelude::{Blackboard, VariableStore};

/// The runtime's live, executable form of an `RtFunctionDesc`: its ops, each
/// with the outputs it last produced and the key they were produced under.
/// A pull computes every reachable op's key, then runs the ones whose key is
/// not the cached one, in index order - operands come before their
/// consumers, which `new` verifies. An op nobody reaches from the output or
/// a sink never runs. See `85-IrGraph and OpList.md` and `graph/key_pass.rs`.
#[derive(Debug)]
pub struct RtFunction {
    desc: Arc<RtFunctionDesc>,
    /// Indexed by `OpIndex`, like `desc.operations`.
    ops: Vec<Box<dyn Operation>>,
    /// Each op's configuration hash, computed once.
    config_hashes: Vec<Key>,
    /// Each `Source::Constant`'s key, computed once; `None` for other sources.
    constant_keys: Vec<Option<Key>>,
    /// Whether the output or a sink depends on the op, by index.
    reachable: Vec<bool>,
    /// Each op's outputs from the last time it ran, with their key.
    /// `Arc` so a reader clones a pointer, not the outputs.
    caches: Vec<Option<Arc<KeyedOutputs>>>,
    /// This pull's keys; `None` for an unreachable op.
    keys: Vec<Option<Key>>,
    /// The ops that ran in the last pull, in index order.
    executed: Vec<OpIndex>,
    frame_histories: FrameHistoryStore,
}

impl RtFunction {
    pub fn new(gpu: &GpuDevice, desc: &RtFunctionDesc) -> Result<Self> {
        verify_operand_order(desc)?;
        let ops = desc
            .operations
            .iter()
            .map(|operation| build_operation(gpu, operation))
            .collect::<Result<Vec<_>>>()?;
        let config_hashes = desc.operations.iter().map(Key::of).collect();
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
            reachable: reachable_ops(desc),
            caches: vec![None; desc.operations.len()],
            keys: vec![None; desc.operations.len()],
            executed: Vec::new(),
            desc: Arc::new(desc.clone()),
            ops,
            config_hashes,
            constant_keys,
            frame_histories: FrameHistoryStore::default(),
        };
        function.warm_up(gpu)?;
        Ok(function)
    }

    /// Runs every op that only creates a device object - a shader module, a
    /// pipeline, a layout, a sampler - from constants alone, so the first
    /// render finds them cached and the shader compiles (100 ms+ for a big
    /// graph, seconds through DX12's compiler) happen where `new` is called:
    /// on a worker, for the editor. Creating a device object has no side
    /// effect, so running it early is safe; nothing else runs (the vault's
    /// `Graph Warm-Up.md`, `217-Instantiation Off the UI Thread.md`).
    fn warm_up(&mut self, gpu: &GpuDevice) -> Result<()> {
        let desc = self.desc.clone();
        // In index order, so an op's inputs are classified before it.
        let mut constant = vec![false; desc.operations.len()];
        for (index, operation) in desc.operations.iter().enumerate() {
            constant[index] = creates_device_object_only(operation)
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
            pull: PullId(0),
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
        for (index, operation) in desc.operations.iter().enumerate() {
            if !constant[index] {
                continue;
            }
            let op = OpIndex(index);
            let key = op_key(op, operation, &self.key_context(&[], &shared))?;
            self.keys[index] = Some(key);
            self.execute_op(op, key, &[], &mut shared)?;
        }
        self.keys.fill(None);
        // Opened for the Gpu-kind ops, with nothing recorded in it.
        if let Some(encoder) = encoder {
            gpu.submit(encoder)?;
        }
        Ok(())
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

    /// One pull: computes every reachable op's key, then runs the ones whose
    /// cached outputs are not under that key, in index order. A hit's
    /// operands all hit too (its key chains theirs), so a hit skips its
    /// whole upstream. `arguments` are what the function was called with,
    /// read by its `GraphInput` sources (the top-level function passes
    /// `&[]`; a `PerChannel` passes the channel buffer; a transition its
    /// two images and the progress).
    pub(crate) fn execute(
        &mut self,
        arguments: &[KeyedData],
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        self.executed.clear();
        self.keys.fill(None);
        let desc = self.desc.clone();
        for (index, operation) in desc.operations.iter().enumerate() {
            if !self.reachable[index] {
                continue;
            }
            let key = op_key(
                OpIndex(index),
                operation,
                &self.key_context(arguments, shared),
            )
            .with_context(|| format!("Operation \"{}\" failed", self.ops[index].label()))?;
            self.keys[index] = Some(key);
        }
        for index in 0..desc.operations.len() {
            let Some(key) = self.keys[index] else {
                continue;
            };
            if self.caches[index]
                .as_ref()
                .is_some_and(|cached| cached.key == key)
            {
                continue;
            }
            self.execute_op(OpIndex(index), key, arguments, shared)?;
        }
        Ok(())
    }

    fn key_context<'a>(
        &'a self,
        arguments: &'a [KeyedData],
        shared: &'a SharedContext<'_>,
    ) -> KeyContext<'a> {
        KeyContext {
            pull: shared.pull,
            variables: shared.variables,
            render_size: shared.render_size,
            audio_capture: shared.audio_capture,
            arguments,
            sources: &self.desc.sources,
            constant_keys: &self.constant_keys,
            config_hashes: &self.config_hashes,
            keys: &self.keys,
        }
    }

    /// Runs one op and caches its outputs under `key`. Its operands must
    /// already be cached.
    fn execute_op(
        &mut self,
        op: OpIndex,
        key: Key,
        arguments: &[KeyedData],
        shared: &mut SharedContext<'_>,
    ) -> Result<()> {
        // TODO(Runtime) Until the encoder redesign (step 3 of the runtime
        // redesign): a Cpu op reading a Gpu op's output flushes the encoder.
        let node_kind = self.ops[op.0].kind();
        let needs_flush = node_kind == OpKind::Cpu
            && shared.encoder.is_some()
            && self.desc.operations[op.0]
                .input_operations()
                .iter()
                .any(|dep| self.ops[dep.0].kind() == OpKind::Gpu);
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

        let outputs = {
            let inputs = OpInputs {
                caches: &self.caches,
                keys: &self.keys,
                sources: &self.desc.sources,
                constant_keys: &self.constant_keys,
                arguments,
            };
            let operation = &mut *self.ops[op.0];
            let mut ctx = GpuContext::new(shared.reborrow(), &mut self.frame_histories, inputs);
            operation
                .execute(&mut ctx)
                .with_context(|| format!("Operation \"{}\" failed", operation.label()))?
        };
        self.caches[op.0] = Some(Arc::new(KeyedOutputs { key, outputs }));
        self.executed.push(op);
        Ok(())
    }

    pub(crate) fn output_data(&self) -> Option<Data> {
        match self.desc.output? {
            OutputPinRef::Operation { op, output } => self.caches[op.0]
                .as_ref()
                .and_then(|cached| cached.outputs.get(output).cloned()),
            // A sequence's output is always an operation; a bare source output is degenerate.
            OutputPinRef::Source(_) => None,
        }
    }

    /// The key the output was produced under in the last pull.
    pub(crate) fn output_key(&self) -> Option<Key> {
        match self.desc.output? {
            OutputPinRef::Operation { op, .. } => {
                self.caches[op.0].as_ref().map(|cached| cached.key)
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

    /// The ops that ran in the last pull, in index order: what a cache miss
    /// cost, for a test or a debug window.
    pub fn executed_ops(&self) -> &[OpIndex] {
        &self.executed
    }

    pub fn op_label(&self, op: OpIndex) -> &str {
        self.ops[op.0].label()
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

/// Which ops the output or a sink depends on: the ones a pull may run.
fn reachable_ops(desc: &RtFunctionDesc) -> Vec<bool> {
    let mut reachable = vec![false; desc.operations.len()];
    let mut roots: Vec<OpIndex> = desc
        .operations
        .iter()
        .enumerate()
        .filter(|(_, operation)| is_sink(operation))
        .map(|(index, _)| OpIndex(index))
        .collect();
    if let Some(OutputPinRef::Operation { op, .. }) = desc.output {
        roots.push(op);
    }
    // Operands come before consumers, so a reverse walk marks every
    // dependency before passing it.
    for root in roots {
        reachable[root.0] = true;
    }
    for index in (0..desc.operations.len()).rev() {
        if reachable[index] {
            for dep in desc.operations[index].input_operations() {
                reachable[dep.0] = true;
            }
        }
    }
    reachable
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
        assert!(function.caches[0].is_some());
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

#[cfg(test)]
mod pull_tests {
    use super::*;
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
        runtime.render(simulation, blackboard, size()).unwrap();
        simulation.function.executed_ops().to_vec()
    }

    fn blackboard() -> Blackboard {
        let mut blackboard = Blackboard::default();
        register_system_variables(&mut blackboard);
        blackboard
    }

    #[test]
    fn a_static_graph_executes_nothing_on_the_second_frame() {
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
        let mut simulation = runtime.simulate(&desc).unwrap();
        let mut blackboard = blackboard();
        assert_eq!(
            frame(&mut runtime, &mut simulation, &mut blackboard),
            [OpIndex(0)]
        );
        assert_eq!(frame(&mut runtime, &mut simulation, &mut blackboard), []);
    }

    #[test]
    fn a_variable_change_reruns_only_its_consumers() {
        let mut sources = Vec::new();
        let color = constant(&mut sources, red());
        let size = constant(&mut sources, Value::ImageSize(ImageSizeValue(size())));
        sources.push(Source::Variable(VariableId("tint".to_owned())));
        let tint = OutputPinRef::Source(SourceIndex(sources.len() - 1));
        let desc = RtFunctionDesc {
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
        };
        let mut runtime = Runtime::new_headless().unwrap();
        let mut simulation = runtime.simulate(&desc).unwrap();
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
            [OpIndex(0), OpIndex(1), OpIndex(2)]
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
        let mut simulation = runtime.simulate(&desc).unwrap();
        let mut blackboard = blackboard();
        frame(&mut runtime, &mut simulation, &mut blackboard);
        frame(&mut runtime, &mut simulation, &mut blackboard);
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
        assert!(RtFunction::new(runtime.gpu(), &desc).is_err());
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
        let mut function = RtFunction::new(runtime.gpu(), &desc).unwrap();
        let no_variables = Blackboard::default();
        let mut encoder = None;
        let mut texture_pool = TexturePool::default();
        let mut flat_colors = FlatColorLibrary::default();
        let mut mipmap_generator = MipmapGenerator::default();
        let mut blitter_cache = BlitterCache::default();
        let mut shared = SharedContext {
            gpu: runtime.gpu(),
            pull: PullId(1),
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
