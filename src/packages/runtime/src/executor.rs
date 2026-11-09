use crate::audio::{AudioDeviceInfo, AudioService};
use crate::gpu::cache_store::MemoryBytes;
use crate::gpu::frame_encoder::STAGING_CHUNK_SIZE;
use crate::gpu::memory_budget::MemoryBudget;
use crate::gpu::wgpu_context::{DeviceGeneration, GpuDevice};
use crate::graph::*;
use crate::image_data::{ImageData, PendingReadback};
use crate::jobs::{
    Evaluation, EvaluationMode, InlineSpawn, JobHandle, JobTable, PendingJobs, PullJobs, Spawn,
};
use crate::output::*;
use crate::prelude::*;
use crate::runtime_handle::RuntimeHandle;
use crate::simulation::{DeviceLost, Simulation};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::path::{Path, PathBuf};
use std::time::Duration;
use utils::ImageSize;
use values::prelude::*;
use variables::prelude::*;
use wgpu::util::StagingBelt;

/// What every simulation shares: the GPU device and the caches on it, the
/// audio input. Holds no function of its own - each caller owns its
/// [`Simulation`]s and runs them through here
/// (`216-Shared Runtime and Simulation.md`). See the vault's `Runtime.md`.
#[derive(Debug)]
pub struct Runtime {
    wgpu: WgpuContext,
    window_output: Option<WindowOutput>,
    store: CacheStore,
    memory_budget: MemoryBudget,
    audio: AudioService,
    /// The staging memory uploads go through, lent to each frame's encoder:
    /// `None` while a frame holds it.
    staging_belt: Option<StagingBelt>,
    /// How many pulls ran: what the next pull's `PullId` is, the clock the
    /// store dates its entries and asked-for keys with.
    pull_count: u64,
    // TODO(Runtime) osc_manager
    /// What a relative file path resolves against. `None`: the working
    /// directory.
    files_root: Option<PathBuf>,
    /// What runs the jobs ops hand off: `InlineSpawn` until the app sets
    /// its own.
    spawner: Arc<dyn Spawn>,
    /// The jobs under way, shared by every simulation.
    jobs: JobTable,
}

impl Runtime {
    pub fn new<W>(window: W, window_size: ImageSize) -> Result<Self>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        // TODO(Runtime) we shouldn't depend on the window like that
        // TODO(Web) a browser can't block on the adapter and device requests:
        // constructing a `Runtime` has to become async.
        #[cfg_attr(
            target_arch = "wasm32",
            expect(
                clippy::disallowed_methods,
                reason = "TODO(Web): a browser cannot block on the GPU requests"
            )
        )]
        let wgpu = {
            pollster::block_on(WgpuContext::new(window, window_size))? // TODO(Runtime) instead of pollster, reuse the tokio runtime?
        };
        let window_output = Some(WindowOutput::new(&wgpu)?);
        Ok(Self::create(wgpu, window_output))
    }

    /// Create a headless Runtime without a window surface.
    pub fn new_headless() -> Result<Self> {
        #[cfg_attr(
            target_arch = "wasm32",
            expect(clippy::disallowed_methods, reason = "TODO(Web): see `new`")
        )]
        let wgpu = pollster::block_on(WgpuContext::new_headless())?;
        Ok(Self::create(wgpu, None))
    }

    /// Create a Runtime that shares an existing wgpu device/queue/adapter, which
    /// must come from `request_gpu` (see `WgpuContext::new_from_existing`).
    pub fn new_from_existing(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Self {
        let wgpu = WgpuContext::new_from_existing(adapter, device, queue);
        Self::create(wgpu, None)
    }

    fn create(wgpu: WgpuContext, window_output: Option<WindowOutput>) -> Self {
        Self {
            staging_belt: Some(StagingBelt::new(
                wgpu.gpu.device.clone(),
                STAGING_CHUNK_SIZE,
            )),
            wgpu,
            window_output,
            store: CacheStore::default(),
            memory_budget: MemoryBudget::default(),
            audio: AudioService::new(),
            pull_count: 0,
            files_root: None,
            spawner: Arc::new(InlineSpawn),
            jobs: JobTable::default(),
        }
    }

    /// What runs the jobs ops hand off - a file read, a decode - instead of
    /// the pull: the app's scheduler. Without one, a job runs at once,
    /// inside the pull.
    pub fn set_spawner(&mut self, spawner: Arc<dyn Spawn>) {
        self.spawner = spawner;
    }

    /// What the files a graph reads by a relative path are relative to: the
    /// project's folder in the editor, the package's in the Player. Cheap
    /// when it doesn't change.
    pub fn set_files_root(&mut self, root: &Path) {
        if self.files_root.as_deref() != Some(root) {
            self.files_root = Some(root.to_owned());
        }
    }

    /// Instantiates `module` into a simulation of its own, for the caller to
    /// step and render, on this thread. [`Self::handle`] does the same from
    /// a worker.
    pub fn instantiate(&self, module: Arc<Module>) -> Result<Simulation> {
        self.handle().instantiate(module)
    }

    /// What instantiating a simulation needs, clonable to any thread. It
    /// carries the files root as it is now: set it first.
    pub fn handle(&self) -> RuntimeHandle {
        RuntimeHandle::new(
            self.wgpu.gpu.clone(),
            self.audio.leases(),
            self.store.clone(),
            self.files_root.clone(),
        )
    }

    /// Drops what the store holds and the staging memory, for fair
    /// benchmarking (`72-Benchmark Cache Reset.md`).
    pub fn clear_caches(&mut self) {
        self.store.clear();
        self.renew_staging_belt();
    }

    fn renew_staging_belt(&mut self) {
        self.staging_belt = Some(StagingBelt::new(
            self.wgpu.gpu.device.clone(),
            STAGING_CHUNK_SIZE,
        ));
    }

    pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>> {
        AudioService::list_devices()
    }

    /// `None` with no audio input open, or while it is disconnected.
    pub fn audio_device_name(&self) -> Result<Option<String>> {
        self.audio.device_name()
    }

    /// Only has effect while some simulation needs audio.
    pub fn set_audio_device(&mut self, device: &AudioDeviceInfo) -> Result<()> {
        self.audio.set_device(device)
    }

    /// Why the audio input a simulation needs is not working, while it
    /// isn't: it could not be opened, or it stopped. An ongoing condition,
    /// for the app to show until it clears.
    pub fn audio_failure(&self) -> Option<Error> {
        self.audio.failure()
    }

    // TODO(Runtime) we should not expose wgpu
    pub fn gpu(&self) -> &GpuDevice {
        &self.wgpu.gpu
    }

    /// A texture from the store's free list, for use outside any pull.
    pub fn acquire_texture(&self, spec: &TextureSpec) -> Result<PooledTexture> {
        self.store.acquire_texture(&self.wgpu.gpu, spec)
    }

    /// What the cache store may hold now, measured, and what it holds.
    pub fn memory_caps_and_use(&mut self) -> (MemoryBytes, MemoryBytes) {
        let in_use = self.store.bytes_in_use();
        let caps = self.memory_budget.caps(&self.wgpu.gpu.adapter, in_use);
        (caps, in_use)
    }

    /// Caps what the cache store holds at `bytes`, on the GPU and in RAM,
    /// instead of what is measured: `None` measures again.
    pub fn set_memory_budget_override(&mut self, bytes: Option<u64>) {
        self.memory_budget.override_in_bytes = bytes;
    }

    /// GPU work between pulls - an upload, a readback - recorded into a
    /// frame encoder of its own and submitted after `work`.
    pub fn with_frame<T>(
        &mut self,
        work: impl FnOnce(&mut FrameContext<'_>) -> Result<T>,
    ) -> Result<T> {
        self.in_frame(|runtime, frame| work(&mut runtime.frame_context(frame)))
    }

    /// Runs `work` with a frame encoder of its own, then submits what it
    /// recorded - even when `work` failed, so the staging belt always comes
    /// back for the next frame.
    fn in_frame<T>(
        &mut self,
        work: impl FnOnce(&mut Self, &mut FrameEncoder) -> Result<T>,
    ) -> Result<T> {
        let mut frame =
            FrameEncoder::new(self.wgpu.gpu.clone(), self.take_belt()?, self.store.clone());
        let result = work(self, &mut frame);
        let flushed = frame.flush();
        self.staging_belt = Some(frame.into_belt());
        let value = result?;
        flushed?;
        Ok(value)
    }

    fn frame_context<'a>(&'a mut self, frame: &'a mut FrameEncoder) -> FrameContext<'a> {
        FrameContext {
            gpu: &self.wgpu.gpu,
            store: &self.store,
            frame,
        }
    }

    fn take_belt(&mut self) -> Result<StagingBelt> {
        self.staging_belt
            .take()
            .internal_context("a frame is already in flight on this runtime")
    }

    pub fn to_gpu_texture(&mut self, image_data: &ImageData) -> Result<PooledTexture> {
        self.with_frame(|ctx| image_data.to_gpu_texture(ctx))
    }

    /// Delivers what the GPU has finished since the last call: the map
    /// callback a `PendingReadback` waits on. Once per frame, by the thread
    /// that owns the queue. A `queue.submit` delivers too, but a frame whose
    /// output is cached submits nothing, and a readback submitted the frame
    /// before would wait forever (`192-Task System.md`).
    pub fn poll_device(&self) -> Result<()> {
        self.wgpu
            .gpu
            .device
            .poll(wgpu::PollType::Poll)
            .map(|_| ())
            .context("GPU poll failed")
    }

    /// Non-blocking: the returned `PendingReadback` is awaited later, or
    /// waited for with `wait_and_read`.
    pub fn submit_image_readback(
        &mut self,
        image_data: &ImageData,
    ) -> Result<PendingReadback> {
        self.with_frame(|ctx| image_data.submit_readback(ctx))
    }

    // See `27-Wgpu Error Handling.md`
    fn recover_from_device_loss(&mut self) -> Result<()> {
        self.wgpu.recreate_device()?;
        if self.wgpu.surface.is_some() {
            self.window_output = Some(WindowOutput::new(&self.wgpu)?);
        }
        self.store.forget_device();
        self.renew_staging_belt();
        Ok(())
    }

    /// Steps `simulation` by the real time elapsed since its last step: see
    /// [`Self::step_by`].
    pub fn step(
        &mut self,
        simulation: &mut Simulation,
        variables: &mut dyn VariableStore,
        render_size: Option<ImageSize>,
        mode: EvaluationMode,
    ) -> Result<Evaluation<()>> {
        let real_delta = simulation.take_real_delta();
        self.step_by(simulation, variables, real_delta, render_size, mode)
    }

    /// Advances the clocks (`Simulation::advance_clocks`), then runs what
    /// moves the simulation - its sinks, a switcher's selection - and its
    /// output at `render_size`, which a render at that size then finds done.
    /// The one call that changes a simulation: once per frame, before
    /// rendering it. `render_size` is `None` for a graph whose output is a
    /// value. A step after one that was `Pending` finishes it instead: it
    /// advances no clock, and `real_delta` is ignored. See
    /// `223-Step and Render.md`.
    pub fn step_by(
        &mut self,
        simulation: &mut Simulation,
        variables: &mut dyn VariableStore,
        real_delta: Duration,
        render_size: Option<ImageSize>,
        mode: EvaluationMode,
    ) -> Result<Evaluation<()>> {
        let start = match simulation.unfinished_step {
            true => StepStart::Resume,
            false => StepStart::Begin,
        };
        if start == StepStart::Begin {
            // A failed step leaves no warning of the last one standing.
            simulation.warnings.clear();
            simulation.advance_clocks(variables, real_delta)?;
            self.store.begin_step();
        }
        let generation = simulation.generation;
        let (evaluation, held) = {
            let Simulation { loaded, state, .. } = &mut *simulation;
            self.checked_pull(
                generation,
                &*variables,
                render_size,
                mode,
                |shared| loaded.step_entry(state, start, shared),
                |output, _| Ok(output.map(|output| output.warnings).unwrap_or_default()),
            )
        };
        if let Some(held) = held {
            simulation.replace_held_jobs(held);
        }
        let evaluation = evaluation
            .map(|evaluation| evaluation.map(|step_warnings| simulation.warnings = step_warnings));
        simulation.unfinished_step = matches!(evaluation, Ok(Evaluation::Pending(_)));
        evaluation
    }

    /// Renders `simulation` as its last step left it, fitted to
    /// `render_size`; `None` for a graph with no output node, which has no
    /// image to show - or, `Loading`, none to show yet. What degrades the
    /// render is dropped: the warnings shown are the step's
    /// (`Simulation::warnings`). Publishes no op output, and what it
    /// changes - an upload published, an op's state behind its lock (a
    /// video decoder's cursor), the working set, the jobs it starts - is
    /// keyed by content: an export at another size between two frames
    /// leaves the next frame as it would have been. Does NOT present to a window. See
    /// `32-Device Loss Check in render().md` and `223-Step and Render.md`.
    pub fn render(
        &mut self,
        simulation: &Simulation,
        variables: &dyn VariableStore,
        render_size: ImageSize,
        mode: EvaluationMode,
    ) -> Result<Evaluation<Option<ImageData>>> {
        // Enforce the invariant that the graph always outputs an image at the
        // requested render_size. Data-source nodes (LoadImage, VideoPlayer) and ISF
        // passes with a custom WIDTH/HEIGHT produce images at their own size; we fit
        // them into render_size here, in one place, instead of injecting a resize node
        // into the graph. `resized()` is a no-op clone when sizes already match.
        // See `81-Render Size at the Output Boundary.md`.
        let fit_to_render_size = ResizeBehaviour {
            placement: ResizePlacement::Fit,
            filter: InterpolationFilter::Linear,
        };
        self.render_entry(
            simulation,
            variables,
            Some(render_size),
            mode,
            |output, ctx| match output.map(|output| output.data.data) {
                Some(Data::Image(image_data)) => Ok(Some(image_data.resized(
                    render_size,
                    fit_to_render_size,
                    ctx,
                )?)),
                Some(_) => Err(internal_error!("Output node should produce an Image")),
                None => Ok(None),
            },
        )
    }

    /// Runs a graph whose output is a CPU value rather than an image, and so has
    /// no render size at all - a graph that asks for one is an error, not a graph
    /// handed a made-up size. `None` when the graph has no output node.
    pub fn execute_value(
        &mut self,
        simulation: &Simulation,
        variables: &dyn VariableStore,
        mode: EvaluationMode,
    ) -> Result<Evaluation<Option<Value>>> {
        self.render_entry(
            simulation,
            variables,
            None,
            mode,
            |output, _| match output.map(|output| output.data.data) {
                Some(Data::Value(value)) => Ok(Some(value)),
                Some(_) => Err(internal_error!("Output node should produce a Value")),
                None => Ok(None),
            },
        )
    }

    /// A render of `simulation`'s entry, its output through `finish_output`
    /// (see [`Self::checked_pull`]); the jobs it asks for, held by the
    /// simulation until its next step.
    fn render_entry<T>(
        &mut self,
        simulation: &Simulation,
        variables: &dyn VariableStore,
        render_size: Option<ImageSize>,
        mode: EvaluationMode,
        finish_output: impl FnOnce(Option<PulledOutput>, &mut FrameContext<'_>) -> Result<T>,
    ) -> Result<Evaluation<T>> {
        let (evaluation, held) = self.checked_pull(
            simulation.generation,
            variables,
            render_size,
            mode,
            |shared| simulation.loaded.render_entry(&simulation.state, shared),
            finish_output,
        );
        if let Some(held) = held {
            simulation.extend_held_jobs(held);
        }
        evaluation
    }

    /// Downloads from GPU if the ImageData only has a GPU texture.
    pub fn to_cpu_image_rgba8(&mut self, image_data: &ImageData) -> Result<image::RgbaImage> {
        self.with_frame(|ctx| image_data.to_cpu_image_rgba8(ctx))
    }

    /// Runs `pull` - a step or a render of a simulation built under
    /// `generation` - bracketed by the device-loss and uncaptured-error
    /// checks every frame needs. See `32-Device Loss Check in render().md`.
    /// `finish_output` runs on the output (`None` for a side-effect-only
    /// graph, with no output node) inside the same frame, before its one
    /// submit: what the boundary does to the output - fitting it to the
    /// render size - is GPU work of the frame too. Returns the jobs the pull
    /// holds, for the simulation to hold: `None` when no pull ran, which
    /// leaves what the simulation holds as it is.
    fn checked_pull<T>(
        &mut self,
        generation: DeviceGeneration,
        variables: &dyn VariableStore,
        render_size: Option<ImageSize>,
        mode: EvaluationMode,
        pull: impl FnOnce(&mut SharedContext<'_>) -> Result<Pulled>,
        finish_output: impl FnOnce(Option<PulledOutput>, &mut FrameContext<'_>) -> Result<T>,
    ) -> (Result<Evaluation<T>>, Option<HashMap<Key, JobHandle>>) {
        if let Some(error) = self.wgpu.take_device_lost_error() {
            if let Err(recovery) = self.recover_from_device_loss() {
                return (Err(recovery), None);
            }
            return (Err(error.attach(DeviceLost)), None);
        }
        if generation != self.wgpu.gpu.generation {
            return (
                Err(internal_error!(
                    "the simulation was built for a GPU device that was lost since: instantiate it again"
                )
                .attach(DeviceLost)),
                None,
            );
        }
        // Catch errors left over from a previous frame (e.g. async validation errors
        // produced after the previous render() returned).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return (Err(error), None);
        }

        let (result, held) = self.pull_in_frame(variables, render_size, mode, pull, finish_output);
        // Catch errors produced during this frame's execution (e.g. invalid pipeline in a draw call).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return (Err(error), Some(held));
        }
        (result, Some(held))
    }

    /// Runs `pull` in a frame of its own, then trims the store to its caps.
    fn pull_in_frame<T>(
        &mut self,
        variables: &dyn VariableStore,
        render_size: Option<ImageSize>,
        mode: EvaluationMode,
        pull: impl FnOnce(&mut SharedContext<'_>) -> Result<Pulled>,
        finish_output: impl FnOnce(Option<PulledOutput>, &mut FrameContext<'_>) -> Result<T>,
    ) -> (Result<Evaluation<T>>, HashMap<Key, JobHandle>) {
        // Opens or closes the audio input as the leases say; what an open
        // one went through, logged; reconnected if lost.
        self.audio.poll();

        self.pull_count += 1;
        self.store.begin_pull(PullId(self.pull_count));
        let mut held = HashMap::new();
        let result = self.in_frame(|runtime, frame| {
            let jobs = PullJobs::new(&runtime.jobs, &*runtime.spawner, mode);
            let pulled = pull(&mut SharedContext {
                gpu: &runtime.wgpu.gpu,
                variables,
                render_size,
                frame,
                store: &runtime.store,
                audio_capture: runtime.audio.capture(),
                files_root: runtime.files_root.as_deref(),
                jobs: &jobs,
            });
            let loading = jobs.is_loading();
            held = jobs.into_held();
            let running: Vec<JobHandle> = held
                .values()
                .filter(|job| job.is_running())
                .cloned()
                .collect();
            let output = match (pulled?, mode) {
                // A sink waiting on a job leaves the step unfinished too.
                (Pulled::Pending, EvaluationMode::Await) => {
                    return Ok(Evaluation::Pending(PendingJobs(running)));
                }
                (Pulled::Ready(_), EvaluationMode::Await) if !running.is_empty() => {
                    return Ok(Evaluation::Pending(PendingJobs(running)));
                }
                (Pulled::Pending, EvaluationMode::Live) => None,
                (Pulled::Ready(output), EvaluationMode::Live | EvaluationMode::Await) => output,
            };
            let finished = finish_output(output, &mut runtime.frame_context(frame))?;
            Ok(match loading {
                true => Evaluation::Loading(finished),
                false => Evaluation::Done(finished),
            })
        });
        // A pull that fails still published what it ran.
        let caps = self
            .memory_budget
            .caps(&self.wgpu.gpu.adapter, self.store.bytes_in_use());
        self.store.trim(caps);
        (result, held)
    }
}
