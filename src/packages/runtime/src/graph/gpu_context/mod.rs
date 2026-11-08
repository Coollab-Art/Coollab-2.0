//! `GpuContext`'s `resolve_*` pin readers are inherent methods contributed by
//! the private `resolve` submodule - nothing is re-exported from it.

mod resolve;

use crate::audio::AudioCapture;
use crate::gpu::texture_blitter::TextureBlitter;
use crate::jobs::PullJobs;
use crate::operations::SwitcherState;
use crate::prelude::*;
use std::path::Path;
use utils::lock;
use variables::prelude::VariableStore;

/// GPU resources for texture-oriented `ImageData` operations (upload, resize,
/// readback), and the frame encoder they record into. From
/// `GpuContext::texture_context` in an op, `Runtime::with_frame` outside a pull.
pub struct TextureContext<'a> {
    pub gpu: &'a GpuDevice,
    pub store: &'a CacheStore,
    pub frame: &'a mut FrameEncoder,
}

impl TextureContext<'_> {
    /// Ops get textures from here, never `device.create_texture()`.
    pub fn acquire_texture(&self, spec: &TextureSpec) -> Result<PooledTexture> {
        self.store.acquire_texture(self.gpu, spec)
    }

    pub fn blitter(&self, format: wgpu::TextureFormat) -> Result<Arc<TextureBlitter>> {
        self.store.blitter(self.gpu, format)
    }

    /// No-op for a texture with a single mip level.
    pub fn generate_mipmaps(&mut self, texture: &wgpu::Texture) -> Result<()> {
        if texture.mip_level_count() <= 1 {
            return Ok(());
        }
        self.store
            .mipmap_pipeline(self.gpu, texture.format())?
            .generate(&self.gpu.device, self.frame.encoder(), texture);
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
        }
    }
}

/// Context passed to each operation's `execute`: the pull's shared context,
/// the call it runs in (to call other functions, and reach the state kept
/// under the call's path), and this operation's inputs (`OpInputs`), which
/// it resolves through the `resolve_*` methods. See `85-IrGraph and
/// OpList.md` and `222-Flat Module.md`.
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
    /// The keys of the outputs of the calls it made that were computed, in
    /// part, from what stands in for a pending op: what the op's output is
    /// keyed by instead of its own key (`228-Async Ops as Jobs.md`).
    stale_calls: Vec<Key>,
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
            stale_calls: Vec::new(),
        }
    }

    /// Calls `function` with `arguments`, as the `slot`-th call this op
    /// makes (a switcher's scene, a channel): each slot keeps a state of its
    /// own. Its warnings become the op's. An error when its output is
    /// pending, which the op passes on: the pull then takes the op as
    /// pending too.
    pub fn call(
        &mut self,
        slot: usize,
        function: FunctionId,
        arguments: &[KeyedData],
    ) -> Result<KeyedData> {
        let path = self.scope.path.child(self.scope.op, slot);
        let output = self
            .scope
            .module
            .pull(
                self.scope.state.reborrow(),
                function,
                path,
                arguments,
                &mut self.shared.reborrow(),
            )?
            .internal_context("a called function has no output")?;
        self.warnings.extend(output.warnings);
        if output.stale {
            self.stale_calls.push(output.data.key);
        }
        Ok(output.data)
    }

    /// Something that degrades the op's output without failing it: it
    /// travels with the output, to whoever shows it.
    pub fn warn(&mut self, warning: Error) {
        self.warnings.push(warning);
    }

    pub(crate) fn take_warnings(&mut self) -> Vec<Error> {
        std::mem::take(&mut self.warnings)
    }

    pub(crate) fn take_stale_calls(&mut self) -> Vec<Key> {
        std::mem::take(&mut self.stale_calls)
    }

    /// How many steps the simulation ran, this one included: what a state's
    /// past is counted in.
    pub fn step_count(&self) -> u64 {
        self.scope.state.read().step_count
    }

    /// What the function the op runs in declares of its state `id`.
    pub fn state_declaration(&self, id: StateId) -> Result<StateDeclaration> {
        self.scope.function.state(id).copied()
    }

    /// The history of the state `id` of the call the op runs in.
    pub fn state_history(&self, id: StateId) -> Option<&StateHistory> {
        self.scope.state.read().states.history(self.scope.path, id)
    }

    /// Records `value` as the state `id`'s value in this step: a step's
    /// work, an error in a render.
    pub fn write_state(&mut self, id: StateId, value: KeyedData) -> Result<()> {
        let history_depth = self.scope.function.state(id)?.history_depth;
        let state = self.scope.state.changeable()?;
        let step = state.step_count;
        state
            .states
            .write(self.scope.path, id, history_depth, step, value);
        Ok(())
    }

    /// Whether the pull is a step, which may change the simulation's state,
    /// rather than a render, which only reads it (`223-Step and
    /// Render.md`).
    // HACK(Switcher) Its one reader, which decides what to change itself
    // until its PinSemantic redesign.
    pub(crate) fn is_step(&self) -> bool {
        self.scope.state.is_step()
    }

    /// Runs `work` with what the running op keeps between frames, under its
    /// call and position - a fresh `State` the first time - and keeps it for
    /// the next frame, whatever `work` returns. A render may run it too: what
    /// an op keeps this way (a decoder's cursor) changes no pixel it shows.
    pub fn with_op_state<State: Default + Send + 'static, Output>(
        &mut self,
        work: impl FnOnce(&mut State, &mut Self) -> Result<Output>,
    ) -> Result<Output> {
        let key = (self.scope.path, self.scope.op);
        let kept = lock(&self.scope.state.read().op_states).remove(&key);
        let mut state = match kept {
            Some(state) => (state as Box<dyn std::any::Any>)
                .downcast::<State>()
                .ok()
                .internal_context("an op's state is of another type than it keeps")?,
            None => Box::default(),
        };
        let output = work(&mut state, self);
        lock(&self.scope.state.read().op_states).insert(key, state);
        output
    }

    // HACK(Switcher) Until its PinSemantic redesign, a switcher keeps a state
    // of its own, under its call path and position.
    pub(crate) fn switcher_state(&self) -> Option<&SwitcherState> {
        self.scope
            .state
            .read()
            .switchers
            .get(&(self.scope.path, self.scope.op))
    }

    /// The switcher's state, to change - which moves its version, and so
    /// its key: a step's work, an error in a render.
    pub(crate) fn change_switcher_state(&mut self) -> Result<&mut SwitcherState> {
        let key = (self.scope.path, self.scope.op);
        Ok(self
            .scope
            .state
            .changeable()?
            .switchers
            .entry(key)
            .or_default()
            .bump_version())
    }

    /// The key of the running op's output at `index`: what an image the op
    /// makes is identified by.
    pub fn output_key(&self, index: usize) -> Key {
        Key::of(&(self.op_key, index))
    }

    pub fn texture_context(&mut self) -> TextureContext<'_> {
        TextureContext {
            gpu: self.shared.gpu,
            store: self.shared.store,
            frame: self.shared.frame,
        }
    }

    /// Ops get textures from here, never `device.create_texture()`.
    pub fn acquire_texture(&mut self, spec: &TextureSpec) -> Result<PooledTexture> {
        self.texture_context().acquire_texture(spec)
    }

    /// A buffer from the free list, holding `bytes` once the frame's upload
    /// ran. `usage` is what the buffer is bound as; `COPY_DST` is added.
    pub fn upload_buffer(
        &mut self,
        usage: wgpu::BufferUsages,
        bytes: &[u8],
    ) -> Result<PooledBuffer> {
        let buffer = self.shared.store.acquire_buffer(
            self.shared.gpu,
            &BufferSpec {
                size: padded_buffer_size(bytes.len()),
                usage: usage | wgpu::BufferUsages::COPY_DST,
            },
        )?;
        self.shared.frame.write_buffer(&buffer, bytes)?;
        Ok(buffer)
    }

    pub fn generate_mipmaps(&mut self, texture: &wgpu::Texture) -> Result<()> {
        self.texture_context().generate_mipmaps(texture)
    }
}
