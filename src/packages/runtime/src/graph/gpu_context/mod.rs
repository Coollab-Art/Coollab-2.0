//! `GpuContext`'s `resolve_*` pin readers are inherent methods contributed by
//! the private `resolve` submodule - nothing is re-exported from it.

mod resolve;

use crate::Counter;
use crate::audio::AudioCapture;
use crate::gpu::texture_blitter::TextureBlitter;
use crate::graph::PullKind;
use crate::jobs::PullJobs;
use crate::op_profiler::OpSamples;
use crate::operations::SwitcherState;
use crate::prelude::*;
use std::path::Path;
use utils::lock;
use variables::prelude::VariableStore;

/// What records into the frame and allocates from the store, in an op
/// (`GpuContext::frame_context`) or outside a pull (`Runtime::with_frame`).
pub struct FrameContext<'a> {
    pub gpu: &'a GpuDevice,
    pub store: &'a CacheStore,
    pub frame: &'a mut FrameEncoder,
}

impl FrameContext<'_> {
    /// Textures come from here, never `device.create_texture()`.
    pub fn acquire_texture(&self, spec: &TextureSpec) -> Result<PooledTexture> {
        self.store.acquire_texture(self.gpu, spec)
    }

    /// A buffer from the free list, holding `bytes` once the frame's upload
    /// ran. `usage` is what the buffer is bound as; `COPY_DST` is added.
    pub fn upload_buffer(
        &mut self,
        usage: wgpu::BufferUsages,
        bytes: &[u8],
    ) -> Result<PooledBuffer> {
        let buffer = self.store.acquire_buffer(
            self.gpu,
            &BufferSpec {
                size: padded_buffer_size(bytes.len()),
                usage: usage | wgpu::BufferUsages::COPY_DST,
            },
        )?;
        self.frame.write_buffer(&buffer, bytes)?;
        Ok(buffer)
    }

    /// Records a blit of `source` into mip 0 of `destination`, which has the
    /// `RENDER_ATTACHMENT` usage, its parameters uploaded in the frame.
    pub fn blit(
        &mut self,
        source: &wgpu::TextureView,
        destination: &PooledTexture,
        settings: BlitSettings,
    ) -> Result<()> {
        let blitter = self.store.blitter(self.gpu, destination.format())?;
        let params = self.upload_buffer(wgpu::BufferUsages::UNIFORM, &settings.uniform_bytes())?;
        let mut pass = self.frame.begin_render_pass(
            Some("TextureBlitter"),
            &[Some(TextureBlitter::color_attachment(
                destination.base_level_view(),
                &settings,
            ))],
            None,
        );
        blitter.blit(&self.gpu.device, &mut pass, source, &settings, &params);
        Ok(())
    }

    /// No-op for a texture with a single mip level.
    pub fn generate_mipmaps(&mut self, texture: &PooledTexture) -> Result<()> {
        if texture.mip_level_count() <= 1 {
            return Ok(());
        }
        self.frame.count(Counter::MipmapGenerations);
        self.store
            .mipmap_pipeline(self.gpu, texture.format())?
            .generate(&self.gpu.device, self.frame, texture);
        Ok(())
    }
}

/// What a pull runs in, shared by every op and every function it calls.
pub struct SharedContext<'a> {
    pub gpu: &'a GpuDevice,
    pub variables: &'a dyn VariableStore,
    /// `None` for a graph whose output is a CPU value: there is no image
    /// being produced, so there is no size for `Source::RenderSize` to mean,
    /// and asking for one is an error rather than a made-up default. See
    /// `159-Text Snapshot Tests.md`.
    pub render_size: Option<ImageSize>,
    /// Where every GPU command of the pull is recorded: an op never creates
    /// an encoder or calls `queue.write_*` itself.
    pub frame: &'a mut FrameEncoder,
    pub store: &'a CacheStore,
    pub audio_capture: Option<&'a AudioCapture>,
    /// What a relative file path resolves against; `None`: the working
    /// directory.
    pub files_root: Option<&'a Path>,
    /// What runs the jobs the pull's ops hand off, and how the pull takes
    /// one not done.
    pub(crate) jobs: &'a PullJobs<'a>,
    /// Where each call's ops say what became of them, when the pull is
    /// profiled (`OpProfiler`).
    pub(crate) op_samples: Option<&'a mut OpSamples>,
}

impl SharedContext<'_> {
    /// Reborrow all fields with a shorter lifetime.
    pub fn reborrow(&mut self) -> SharedContext<'_> {
        SharedContext {
            gpu: self.gpu,
            variables: self.variables,
            render_size: self.render_size,
            frame: self.frame,
            store: self.store,
            audio_capture: self.audio_capture,
            files_root: self.files_root,
            jobs: self.jobs,
            op_samples: self.op_samples.as_deref_mut(),
        }
    }
}

/// Context passed to each operation's `execute`: the pull's shared context,
/// the call it runs in (to call other functions, and reach the state kept
/// under the call's path), and this operation's inputs (`OpInputs`), which
/// it resolves through the `resolve_*` methods. See
/// `85-IrGraph and OpList.md` and `222-Flat Module.md`.
pub struct GpuContext<'a> {
    pub shared: SharedContext<'a>,
    pub(crate) scope: CallScope<'a>,
    inputs: OpInputs<'a>,
    /// The operands' outputs the pull handed over to the op, their last
    /// reader, each read by one of its pins alone: what `take` returns by
    /// value, `None` once taken.
    handed_over: Vec<((OpIndex, usize), Option<Data>)>,
    /// The running op's key.
    op_key: Key,
    /// What degrades the op's output: its own warnings, and those of the
    /// calls it made.
    warnings: Vec<Error>,
}

/// What `ctx.call` gave an op: the callee's output (its warnings already the
/// op's), or pending.
#[derive(Debug)]
pub enum CallOutcome {
    Output(KeyedData),
    /// The callee waits on a job: the op calling it has nothing to output
    /// yet either, and returns `OpOutput::Pending`.
    Pending,
}

/// What an op whose output is the call's returns.
impl From<CallOutcome> for OpOutput {
    fn from(outcome: CallOutcome) -> Self {
        match outcome {
            CallOutcome::Output(output) => OpOutput::Ready(vec![output.data]),
            CallOutcome::Pending => OpOutput::Pending,
        }
    }
}

impl<'a> GpuContext<'a> {
    pub(crate) fn new(
        shared: SharedContext<'a>,
        scope: CallScope<'a>,
        inputs: OpInputs<'a>,
        handed_over: Vec<((OpIndex, usize), Option<Data>)>,
        op_key: Key,
    ) -> Self {
        Self {
            shared,
            scope,
            inputs,
            handed_over,
            op_key,
            warnings: Vec::new(),
        }
    }

    /// Makes the op's `slot`-th call (a switcher's scene, a channel), which
    /// runs what `Operation::call_slots` says, with `arguments`: each slot
    /// keeps a state of its own. Its warnings become the op's.
    pub fn call(&mut self, slot: usize, arguments: &[KeyedData]) -> Result<CallOutcome> {
        let (function, path) = self
            .scope
            .path
            .call_at(self.scope.function, self.scope.op, slot)?;
        let pulled = self.scope.module.pull(
            self.scope.state.reborrow(),
            function,
            path,
            arguments,
            &mut self.shared.reborrow(),
        )?;
        let Pulled::Ready(output) = pulled else {
            return Ok(CallOutcome::Pending);
        };
        let output = output.internal_context("a called function has no output")?;
        self.warnings.extend(output.warnings);
        Ok(CallOutcome::Output(output.data))
    }

    /// Something that degrades the op's output without failing it: it
    /// travels with the output, to whoever shows it.
    pub fn warn(&mut self, warning: Error) {
        self.warnings.push(warning);
    }

    pub(crate) fn take_warnings(&mut self) -> Vec<Error> {
        std::mem::take(&mut self.warnings)
    }

    /// How many steps the simulation ran, this one included: what a state's
    /// past is counted in.
    pub fn step_count(&self) -> u64 {
        self.scope.state.read().step_count
    }

    /// What the function the op runs in declares of its state `id`.
    pub fn state_declaration(&self, id: StateId) -> Result<&StateDeclaration> {
        self.scope.function.state(id)
    }

    /// The history of the state `id` of the call the op runs in.
    pub fn state_history(&self, id: StateId) -> Option<&StateHistory> {
        self.scope.state.read().states.history(&self.scope.path, id)
    }

    /// Records `value` as the state `id`'s value in this step: a step's
    /// work, an error in a render.
    pub fn write_state(&mut self, id: StateId, value: KeyedData) -> Result<()> {
        let history_depth = self.scope.function.state(id)?.history_depth;
        let state = self.scope.state.changeable()?;
        let step = state.step_count;
        state
            .states
            .write(&self.scope.path, id, history_depth, step, value);
        Ok(())
    }

    // HACK(Switcher) Its one reader, which decides what to change itself
    // until its PinSemantic redesign.
    pub(crate) fn pull_kind(&self) -> PullKind {
        self.scope.state.pull_kind()
    }

    pub(crate) fn is_step(&self) -> bool {
        self.pull_kind() == PullKind::Step
    }

    /// Runs `work` with what the running op keeps between frames, under its
    /// call and position - a fresh `State` the first time - and keeps it for
    /// the next frame, whatever `work` returns. A render may run it too: what
    /// an op keeps this way (a decoder's cursor) changes no pixel it shows.
    pub fn with_op_memory<State: Default + Send + 'static, Output>(
        &mut self,
        work: impl FnOnce(&mut State, &mut Self) -> Result<Output>,
    ) -> Result<Output> {
        let key = (self.scope.path.clone(), self.scope.op);
        let kept = lock(&self.scope.state.read().op_memory).remove(&key);
        let mut state = match kept {
            Some(state) => (state as Box<dyn std::any::Any>)
                .downcast::<State>()
                .ok()
                .internal_context("an op's state is of another type than it keeps")?,
            None => Box::default(),
        };
        let output = work(&mut state, self);
        lock(&self.scope.state.read().op_memory).insert(key, state);
        output
    }

    // HACK(Switcher) Until its PinSemantic redesign, a switcher keeps a state
    // of its own, under its call path and position.
    pub(crate) fn switcher_state(&self) -> Option<&SwitcherState> {
        self.scope
            .state
            .read()
            .switchers
            .get(&(self.scope.path.clone(), self.scope.op))
    }

    /// The switcher's state, to change - which moves its version, and so
    /// its key: a step's work, an error in a render.
    pub(crate) fn change_switcher_state(&mut self) -> Result<&mut SwitcherState> {
        let key = (self.scope.path.clone(), self.scope.op);
        let state = self
            .scope
            .state
            .changeable()?
            .switchers
            .entry(key)
            .or_default();
        state.version += 1;
        Ok(state)
    }

    /// What the running op is called (`Operation::display_label`).
    pub fn op_label(&self) -> Result<&str> {
        let op = self.scope.op;
        Ok(self
            .scope
            .function
            .operations
            .get(op.0)
            .with_internal_context(|| format!("the running op {op:?} is not in its function"))?
            .display_label())
    }

    /// The key of the running op's output at `index`: what an image the op
    /// makes is identified by.
    pub fn output_key(&self, index: usize) -> Key {
        self.op_key.of_output(index)
    }

    pub fn frame_context(&mut self) -> FrameContext<'_> {
        FrameContext {
            gpu: self.shared.gpu,
            store: self.shared.store,
            frame: self.shared.frame,
        }
    }

    /// As `FrameContext::acquire_texture`.
    pub fn acquire_texture(&mut self, spec: &TextureSpec) -> Result<PooledTexture> {
        self.frame_context().acquire_texture(spec)
    }

    /// As `FrameContext::upload_buffer`.
    pub fn upload_buffer(
        &mut self,
        usage: wgpu::BufferUsages,
        bytes: &[u8],
    ) -> Result<PooledBuffer> {
        self.frame_context().upload_buffer(usage, bytes)
    }

    pub fn generate_mipmaps(&mut self, texture: &PooledTexture) -> Result<()> {
        self.frame_context().generate_mipmaps(texture)
    }
}
