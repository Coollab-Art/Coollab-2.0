//! `GpuContext`'s `resolve_*` pin readers are inherent methods contributed by
//! the private `resolve` submodule - nothing is re-exported from it.

mod resolve;

use crate::Counter;
use crate::audio::AudioCapture;
use crate::files::Files;
use crate::gpu::cache_store::{KeyAsked, MemoryBytes};
use crate::gpu::texture_blitter::TextureBlitter;
use crate::graph::loaded_executable::{DecidedCall, DecidedCalls, make_call};
use crate::jobs::PullJobs;
use crate::op_profiler::OpSamples;
use crate::prelude::*;
use crate::tables::AuthoredTables;
use crate::value_store::ValueStore;
use std::collections::BTreeMap;
use utils::lock;

/// What records into the frame and allocates from the store, in an op
/// (`GpuContext::frame_context`) or outside a pull (`Runtime::with_frame`).
pub struct FrameContext<'a> {
    pub gpu: &'a GpuDevice,
    pub store: &'a CacheStore,
    pub frame: &'a mut FrameEncoder,
}

impl FrameContext<'_> {
    /// What `taken` hands over, when its taker holds it alone, counted as
    /// an in-place write, or when it was made for its taker, not counted;
    /// otherwise what `otherwise` makes of it - a copy, a fresh allocation.
    /// The one place a write or a reuse of a pooled resource decides between
    /// them: only the taker knows whether it writes what it took (the GPU
    /// sort reads some of its inputs alone and never writes them). See
    /// `225-Ownership and In-Place Writes.md`.
    pub fn reuse_or<Handle: PooledHandle>(
        &mut self,
        taken: Taken<Handle>,
        otherwise: impl FnOnce(Handle, &mut Self) -> Result<Handle>,
    ) -> Result<Handle> {
        let handover = taken.handover();
        let handle = taken.into_handle();
        match handover {
            Handover::Alone => {
                self.frame.count(Counter::InPlaceWrites);
                Ok(handle)
            }
            Handover::Fresh => Ok(handle),
            Handover::Shared => otherwise(handle, self),
        }
    }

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
        blitter.blit(&self.gpu.device, &mut pass, source, &params);
        Ok(())
    }

    /// Each level filtered from the one above as `conversion` says. No-op
    /// for a texture with a single mip level.
    pub fn generate_mipmaps(
        &mut self,
        texture: &PooledTexture,
        conversion: TexelConversion,
    ) -> Result<()> {
        if !texture.has_mip_chain() {
            return Ok(());
        }
        self.frame.count(Counter::MipmapGenerations);
        self.store
            .mipmap_pipeline(self.gpu, texture.format(), conversion)?
            .generate(&self.gpu.device, self.frame, texture);
        Ok(())
    }

    /// The twin kept under `key` - data in its other form, an upload or a
    /// readback - by this frame or an earlier one.
    pub(crate) fn find_twin(&self, key: Key) -> Option<Data> {
        let twin = self.frame.find_held(key).or_else(|| self.store.get(key))?;
        twin.outputs.first().cloned().flatten()
    }

    /// As `find_twin`, also saying whether `key` was asked for in an earlier
    /// step, recording it as asked for in this one: whether a twin made now,
    /// kept once the frame is long gone (a readback), is worth keeping.
    pub(crate) fn find_twin_and_record_ask(&self, key: Key) -> (Option<Data>, KeyAsked) {
        let (stored, asked) = self.store.get_and_record_ask(key);
        let twin = self.frame.find_held(key).or(stored);
        (
            twin.and_then(|twin| twin.outputs.first().cloned().flatten()),
            asked,
        )
    }

    /// Keeps `twin` under `key` for this frame, and in the store once the
    /// frame is submitted when `key` was asked for in an earlier step too:
    /// a twin of data that changes every frame is never asked for again.
    pub(crate) fn keep_twin(&mut self, key: Key, twin: Data) {
        let twin = Arc::new(KeyedOutputs::single(key, twin));
        match self.store.get_and_record_ask(key).1 {
            KeyAsked::Again => self.frame.publish_on_submit(twin, Retention::UntilIdle),
            KeyAsked::FirstTime => self.frame.hold_for_the_frame(twin),
        }
    }
}

/// What a pull runs in, shared by every op and every function it calls.
pub struct SharedContext<'a> {
    pub gpu: &'a GpuDevice,
    /// The simulation's values, as its last step left them.
    pub values: &'a ValueStore,
    /// Where every GPU command of the pull is recorded: an op never creates
    /// an encoder or calls `queue.write_*` itself.
    pub frame: &'a mut FrameEncoder,
    pub store: &'a CacheStore,
    /// What the store may hold, measured as the pull began: what a pool
    /// grows within (`OpPoolSnapshot`).
    pub memory_caps: MemoryBytes,
    pub audio_capture: Option<&'a AudioCapture>,
    /// The files graphs read by path: what a relative one resolves against,
    /// and the version each is at.
    pub(crate) files: &'a Files,
    /// The authored tables the simulation holds.
    pub(crate) tables: &'a AuthoredTables,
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
            values: self.values,
            frame: self.frame,
            store: self.store,
            memory_caps: self.memory_caps,
            audio_capture: self.audio_capture,
            files: self.files,
            tables: self.tables,
            jobs: self.jobs,
            op_samples: self.op_samples.as_deref_mut(),
        }
    }
}

/// Context passed to each operation's `execute`: the pull's shared context,
/// the call it runs in (to call other functions, and reach the state kept
/// under the call's path), and this operation's inputs (`PinResolver`), which
/// it resolves through the `resolve_*` methods. See
/// `85-IrGraph and OpList.md` and `222-Flat Module.md`.
pub struct GpuContext<'a> {
    pub shared: SharedContext<'a>,
    pub(crate) scope: CallScope<'a>,
    inputs: PinResolver<'a>,
    /// The operands' outputs the pull handed over to the op, their last
    /// reader, each read by one of its pins alone: what `take` returns by
    /// value, `None` once taken.
    handed_over: Vec<((OpIndex, usize), Option<Data>)>,
    /// The calls the op's plan decided, which its `execute` makes.
    calls: DecidedCalls<'a>,
    /// The running op's key.
    op_key: Key,
    /// What degrades the op's output: its own warnings, and those of the
    /// calls it made.
    warnings: Vec<Error>,
}

/// What a planned call gave an op: the callee's outputs (their warnings
/// already the op's), or pending.
#[derive(Debug)]
pub enum CallOutcome {
    /// One per output of the callee, those the op's readers do not read
    /// absent.
    Outputs(Vec<Option<KeyedData>>),
    /// The callee waits on a job: the op calling it has nothing to output
    /// yet either, and returns `ExecuteOutcome::Pending`.
    Pending,
}

/// What an op whose outputs are the call's returns.
impl From<CallOutcome> for ExecuteOutcome {
    fn from(outcome: CallOutcome) -> Self {
        match outcome {
            CallOutcome::Outputs(outputs) => ExecuteOutcome::ReadyExceptUnread(
                outputs
                    .into_iter()
                    .map(|output| output.map(|output| output.data))
                    .collect(),
            ),
            CallOutcome::Pending => ExecuteOutcome::Pending,
        }
    }
}

impl<'a> GpuContext<'a> {
    pub(crate) fn new(
        shared: SharedContext<'a>,
        scope: CallScope<'a>,
        inputs: PinResolver<'a>,
        handed_over: Vec<((OpIndex, usize), Option<Data>)>,
        calls: DecidedCalls<'a>,
        op_key: Key,
    ) -> Self {
        Self {
            shared,
            scope,
            inputs,
            handed_over,
            calls,
            op_key,
            warnings: Vec::new(),
        }
    }

    /// The planned calls `execute` did not make, and the state, for the pull
    /// to put back.
    pub(crate) fn into_unmade_calls(self) -> (Vec<DecidedCall<'a>>, StateAccess<'a>) {
        (self.calls.calls, self.scope.state)
    }

    /// Makes the call whose outputs are the op's, as its plan says
    /// (`make_planned_call`).
    pub fn make_output_call(&mut self) -> Result<CallOutcome> {
        let output = self
            .calls
            .output
            .internal_context("the op's plan names no call as its output")?;
        self.make_planned_call(output)
    }

    /// How many calls the op's plan decided: a row's each, for an op calling
    /// its body per row.
    pub fn planned_call_count(&self) -> usize {
        self.calls.calls.len()
    }

    /// Makes the `index`-th call the op's plan decided (a switcher's scene, a
    /// channel), at most once: a call made again, or read by a later one,
    /// gives the same output. Its warnings become the op's.
    pub fn make_planned_call(&mut self, index: usize) -> Result<CallOutcome> {
        let (inputs, handed_over) = (&self.inputs, &self.handed_over);
        let made = make_call(
            &mut self.calls.calls,
            index,
            self.scope.executable,
            self.scope.state.reborrow(),
            &mut self.shared.reborrow(),
            &|from| resolve::resolve_data(inputs, handed_over, from),
        )?;
        self.warnings.extend(made.warnings);
        Ok(match made.outputs {
            Some(outputs) => CallOutcome::Outputs(outputs.clone()),
            None => CallOutcome::Pending,
        })
    }

    /// Something that degrades the op's output without failing it: it
    /// travels with the output, to whoever shows it.
    pub fn warn(&mut self, warning: Error) {
        self.warnings.push(warning);
    }

    /// Warns of each cause in `causes`, holding now: with the warning it got
    /// the first run it held, kept in op memory and given again unchanged
    /// while it holds - one warning as long as its cause, never a new one each
    /// run - and forgotten once it no longer does.
    pub fn warn_while_it_holds<Cause: Ord + Send + 'static>(
        &mut self,
        causes: impl IntoIterator<Item = (Cause, impl FnOnce() -> Error)>,
    ) -> Result<()> {
        let causes: Vec<_> = causes.into_iter().collect();
        // Nothing to warn of, nor to forget.
        if causes.is_empty() && !self.has_op_memory() {
            return Ok(());
        }
        self.with_op_memory(|warned: &mut BTreeMap<Cause, Error>, ctx| {
            warned.retain(|kept, _| causes.iter().any(|(cause, _)| cause == kept));
            for (cause, warning) in causes {
                ctx.warn(warned.entry(cause).or_insert_with(warning).clone());
            }
            Ok(())
        })
    }

    /// Whether the running op keeps anything between frames
    /// (`with_op_memory`).
    fn has_op_memory(&self) -> bool {
        let key = (self.scope.path.clone(), self.scope.op);
        lock(&self.scope.state.read().op_memory).contains_key(&key)
    }

    pub(crate) fn take_warnings(&mut self) -> Vec<Error> {
        std::mem::take(&mut self.warnings)
    }

    /// The identity of the seed of the state `id` (`seed_stamp`).
    pub(crate) fn seed_identity(&self, id: StateId) -> Result<Key> {
        self.scope.seed_identities.of(id)
    }

    /// Records `value` as the state `id`'s value in this step, stamped
    /// `seed_stamp` (`state_store::seed_stamp`): a step's work, an error in
    /// a render.
    pub fn write_state(&mut self, id: StateId, value: KeyedData, seed_stamp: Key) -> Result<()> {
        let history_depth = self.scope.function.code.state(id)?.history_depth;
        let state = self.scope.state.changeable()?;
        let entry = StateEntry {
            step: state.steps_of(&self.scope.path),
            value,
            seed_stamp,
        };
        state
            .states
            .write(&self.scope.path, id, history_depth, entry);
        Ok(())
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

    /// What the running op is called (`DataFunction::display_label`): its wgpu
    /// objects' label, its job's name. Shared by every placement of its
    /// function, so it never says which UiNode runs it.
    pub fn op_label(&self) -> Result<&'a str> {
        self.scope.function.display_label(self.scope.op)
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
}

/// `work` recorded in one frame of pull `pull`, a step of its own, then
/// submitted. A call the GPU refused fails the test with what it said, even
/// when `work` failed first on the wrong data the refusal left.
#[cfg(test)]
pub(crate) fn in_frame<T>(
    runtime: &crate::Runtime,
    store: &CacheStore,
    pull: u64,
    work: impl FnOnce(&mut FrameContext<'_>) -> T,
) -> T {
    store.begin_step();
    store.begin_pull(PullId(pull));
    let gpu = runtime.gpu();
    let mut frame = FrameEncoder::with_new_belt(gpu.clone(), store.clone());
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        work(&mut FrameContext {
            gpu,
            store,
            frame: &mut frame,
        })
    }));
    let flushed = frame.flush();
    if let Some(error) = runtime.take_uncaptured_error() {
        panic!("the GPU refused a call of the frame: {error:?}");
    }
    flushed.unwrap();
    result.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}
