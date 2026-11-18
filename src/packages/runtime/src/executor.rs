use crate::audio::{AudioDeviceInfo, AudioService};
use crate::counters::CounterSnapshot;
use crate::files::Files;
use crate::gpu::cache_store::MemoryBytes;
use crate::gpu::frame_encoder::new_staging_belt;
use crate::gpu::memory_budget::MemoryBudget;
use crate::gpu::resource_report::GpuResourceReport;
use crate::gpu::resource_report::{GpuAllocatorTotals, HeldResources};
use crate::gpu::wgpu_context::{DeviceGeneration, GpuDevice};
use crate::graph::*;
use crate::image_data::{ImageData, PendingReadback};
use crate::jobs::{EvaluationMode, HeldJobs, InlineSpawn, JobTable, PullJobs, Spawn};
use crate::op_profiler::{OpProfiler, OpSamples, PullGpuTime};
use crate::output::*;
use crate::prelude::*;
use crate::runtime_handle::RuntimeHandle;
use crate::simulation::{DeviceLost, Simulation};
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use slots::InheritedRole;
use slots::prelude::*;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::time::SystemTime;
use utils::ImageSize;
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
    /// How many pulls ran: what the next pull's `PullId` is, ordering the
    /// store's entries the least recently used first.
    pull_count: u64,
    // TODO(Runtime) osc_manager
    /// The files graphs read by path: what a relative one resolves against,
    /// and the version each is at.
    files: Files,
    /// What runs the jobs ops hand off: `InlineSpawn` until the app sets
    /// its own.
    spawner: Arc<dyn Spawn>,
    /// The jobs under way, shared by every simulation.
    jobs: JobTable,
}

/// What the driver gives for each role the entry function reads: asked
/// once per role parameter, so a scene reading no render size is never given
/// one. Each driver answers every inherited role, giving an error for one it
/// has no value of (`249-Role Parameters.md`).
pub type RoleProvider<'a> = &'a dyn Fn(&InheritedRole) -> Result<Value>;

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
            staging_belt: Some(new_staging_belt(&wgpu.gpu)),
            wgpu,
            window_output,
            store: CacheStore::default(),
            memory_budget: MemoryBudget::default(),
            audio: AudioService::new(),
            pull_count: 0,
            files: Files::default(),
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
        self.files.set_root(root);
    }

    /// Notes that the files at `paths` changed, relative to the files root or
    /// absolute: what reads them without a content hash reads them again at
    /// its next pull, in every simulation (`246-File Versions.md`).
    pub fn files_changed(&self, paths: impl IntoIterator<Item = PathBuf>) {
        self.files.changed(paths);
    }

    /// Every file a graph read without a content hash under the current
    /// files root, a path a variable or a pin gives included: resolved, with
    /// when it was last read. A file changed since is to be said changed
    /// ([`Self::files_changed`]).
    pub fn files_read(&self) -> Vec<(PathBuf, SystemTime)> {
        self.files.read()
    }

    /// Moves when [`Self::files_read`] gains a file.
    pub fn files_read_revision(&self) -> u64 {
        self.files.read_revision()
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
            self.files.clone(),
        )
    }

    /// Drops what the store holds and the staging memory, for fair
    /// benchmarking (`72-Benchmark Cache Reset.md`).
    pub fn clear_caches(&mut self) {
        self.store.clear();
        self.renew_staging_belt();
    }

    /// Drops every cached output but the device objects (shaders,
    /// pipelines, layouts), for a benchmark's warm first frame: a fresh
    /// simulation then runs every op that computes, none that compiles.
    pub fn keep_only_device_objects_in_cache(&mut self) {
        self.store.keep_only_device_objects();
    }

    /// Waits until the GPU has run everything submitted: what ends a timed
    /// frame in a benchmark. Blocks; never in a frame of an app. Native only:
    /// a browser cannot wait on the GPU.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_until_idle(&self) -> Result<()> {
        self.wgpu.gpu.wait_until_idle()
    }

    fn renew_staging_belt(&mut self) {
        self.staging_belt = Some(new_staging_belt(&self.wgpu.gpu));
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

    /// What the runtime did so far, counted: what a test diffs around a frame
    /// to assert an optimization happened.
    pub fn counter_snapshot(&self) -> CounterSnapshot {
        self.store.counters().snapshot()
    }

    /// Whether the device times passes, so an `OpProfiler` gets GPU times.
    pub fn has_gpu_timestamps(&self) -> bool {
        self.wgpu
            .gpu
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
    }

    /// What the GPU holds, as wgpu counts it.
    pub fn gpu_resource_report(&self) -> GpuResourceReport {
        GpuResourceReport::of(&self.wgpu.gpu.device)
    }

    /// What the driver's allocator holds, where the backend sub-allocates:
    /// costlier than the counts, so asked apart.
    pub fn gpu_allocator_totals(&self) -> Option<GpuAllocatorTotals> {
        GpuAllocatorTotals::of(&self.wgpu.gpu.device)
    }

    /// What the cache store holds, from the descriptors of what it made: the
    /// same on every machine.
    pub fn cache_bytes_in_use(&self) -> MemoryBytes {
        self.store.bytes_in_use()
    }

    /// What the GPU and the cache store hold.
    pub fn held_resources(&self) -> HeldResources {
        HeldResources {
            gpu: self.gpu_resource_report(),
            cache: self.store.report(),
        }
    }

    /// What the cache store may hold now, measured, and what it holds.
    pub fn memory_caps_and_use(&mut self) -> (MemoryBytes, MemoryBytes) {
        let in_use = self.cache_bytes_in_use();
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
        let result = frame.flush_after(result);
        self.staging_belt = Some(frame.into_belt());
        result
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

    /// The image with its mip chain, on the GPU, for a display that shows it
    /// smaller than it is: a sampler reading its levels filters it rather
    /// than aliasing. Under [`ImageData::mipmapped_key`].
    pub fn mipmapped(&mut self, image_data: &ImageData) -> Result<(ImageData, PooledTexture)> {
        self.with_frame(|ctx| {
            let mipmapped = image_data.mipmapped(image_data.mipmapped_key(), ctx)?;
            let texture = mipmapped.to_gpu_texture(ctx)?;
            Ok((mipmapped, texture))
        })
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

    /// Takes into `profiler` the GPU times of its earlier pulls that came
    /// back since. Never waits; once per frame, like [`Self::poll_device`],
    /// which it does. A profiled pull takes them in too: this is for a
    /// profile read between pulls.
    pub fn poll_profiles(&self, profiler: &mut OpProfiler) -> Result<()> {
        self.poll_device()?;
        profiler.collect_gpu_times()
    }

    /// Non-blocking: the returned `PendingReadback` is awaited later, or
    /// waited for with `wait_and_read`.
    pub fn submit_image_readback(&mut self, image_data: &ImageData) -> Result<PendingReadback> {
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
    pub fn step<M: EvaluationMode>(
        &mut self,
        simulation: &mut Simulation,
        variables: &mut dyn VariableStore,
        roles: RoleProvider<'_>,
        profiler: Option<&mut OpProfiler>,
    ) -> Result<M::Outcome<()>> {
        let real_delta = simulation.take_real_delta();
        self.step_by::<M>(simulation, variables, real_delta, roles, profiler)
    }

    /// Advances the clocks (`Simulation::advance_clocks`), then runs what
    /// moves the simulation - its sinks, a switcher's selection - and its
    /// output, given what `roles` gives, which a render given the same then
    /// finds done. The one call that changes a simulation: once per frame,
    /// before rendering it. Under [`Await`], a step after one that was pending finishes it
    /// instead: it advances no clock, and `real_delta` is ignored. With a
    /// `profiler`, what became of each op is measured into it. See
    /// `223-Step and Render.md`.
    #[instrument(skip_all)]
    pub fn step_by<M: EvaluationMode>(
        &mut self,
        simulation: &mut Simulation,
        variables: &mut dyn VariableStore,
        real_delta: Duration,
        roles: RoleProvider<'_>,
        profiler: Option<&mut OpProfiler>,
    ) -> Result<M::Outcome<()>> {
        let begins = !simulation.unfinished_step;
        if begins {
            // A failed step leaves no warning of the last one standing.
            simulation.warnings.clear();
            simulation.advance_clocks(variables, real_delta)?;
            self.store.begin_step();
        }
        let generation = simulation.generation;
        let (evaluation, held) = {
            let Simulation {
                loaded,
                state,
                warnings,
                ..
            } = &mut *simulation;
            self.checked_pull::<M, ()>(
                generation,
                &*variables,
                PullProfiling {
                    kind: PullKind::Step,
                    profiler,
                },
                |shared| {
                    if begins {
                        state.begin_step();
                    }
                    loaded.step_entry(state, roles, shared)
                },
                |output, _| {
                    *warnings = output.map(|output| output.warnings).unwrap_or_default();
                    Ok(())
                },
            )
        };
        if let Some(held) = held {
            simulation.replace_held_jobs(held);
        }
        simulation.unfinished_step = evaluation.as_ref().is_ok_and(M::is_pending);
        evaluation
    }

    /// Renders `simulation` as its last step left it, given what `roles`
    /// gives (an export answers the render size with its own), fitted to
    /// the render size `roles` gives; `None` for a graph with no output node, which has no
    /// image to show - or, [`LiveEvaluation::Loading`], none to show yet.
    /// What degrades the render is dropped: the warnings shown are the
    /// step's (`Simulation::warnings`). Publishes no op output, and what it
    /// changes - an upload published, an op's state behind its lock (a
    /// video decoder's cursor), the working set, the jobs it starts - is
    /// keyed by content: an export at another size between two frames
    /// leaves the next frame as it would have been. Does NOT present to a window. See
    /// `32-Device Loss Check in render().md` and `223-Step and Render.md`.
    #[instrument(skip_all)]
    pub fn render<M: EvaluationMode>(
        &mut self,
        simulation: &Simulation,
        variables: &dyn VariableStore,
        roles: RoleProvider<'_>,
        profiler: Option<&mut OpProfiler>,
    ) -> Result<M::Outcome<Option<ImageData>>> {
        // TODO(Slots) the sinks fit what reaches them, each with its own
        // policy, once size promises exist (step 5 of the slots plan).
        // Enforce the invariant that the graph always outputs an image at the
        // requested size. Data-source nodes (LoadImage, VideoPlayer) and ISF
        // passes with a custom WIDTH/HEIGHT produce images at their own size; we fit
        // them into the render size here, in one place, instead of injecting a resize node
        // into the graph, kept like an op's output so a still graph resizes it once.
        // See `81-Render Size at the Output Boundary.md`.
        let fit_to_render_size = ResizeBehaviour {
            placement: ResizePlacement::Fit,
            filter: InterpolationFilter::Linear,
        };
        self.render_entry::<M, _>(
            simulation,
            variables,
            roles,
            profiler,
            |output, ctx| match output.map(|output| output.data.data) {
                Some(Data::Image(image_data)) => {
                    let Value::ImageSize(render_size) = roles(&InheritedRole::render_size())?
                    else {
                        return Err(internal_error!("a render size is an image size"));
                    };
                    Ok(Some(image_data.fitted_to_render_size(
                        render_size.0,
                        fit_to_render_size,
                        ctx,
                    )?))
                }
                Some(_) => Err(internal_error!("Output node should produce an Image")),
                None => Ok(None),
            },
        )
    }

    /// Runs a graph whose output is a CPU value rather than an image. `None`
    /// when the graph has no output node.
    #[instrument(skip_all)]
    pub fn execute_value<M: EvaluationMode>(
        &mut self,
        simulation: &Simulation,
        variables: &dyn VariableStore,
        roles: RoleProvider<'_>,
        profiler: Option<&mut OpProfiler>,
    ) -> Result<M::Outcome<Option<Value>>> {
        self.render_entry::<M, _>(
            simulation,
            variables,
            roles,
            profiler,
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
    fn render_entry<M: EvaluationMode, T>(
        &mut self,
        simulation: &Simulation,
        variables: &dyn VariableStore,
        roles: RoleProvider<'_>,
        profiler: Option<&mut OpProfiler>,
        finish_output: impl FnOnce(Option<PulledOutput>, &mut FrameContext<'_>) -> Result<T>,
    ) -> Result<M::Outcome<T>> {
        let (evaluation, held) = self.checked_pull::<M, T>(
            simulation.generation,
            variables,
            PullProfiling {
                kind: PullKind::Render,
                profiler,
            },
            |shared| {
                simulation
                    .loaded
                    .render_entry(&simulation.state, roles, shared)
            },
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
    fn checked_pull<M: EvaluationMode, T>(
        &mut self,
        generation: DeviceGeneration,
        variables: &dyn VariableStore,
        profiling: PullProfiling<'_>,
        pull: impl FnOnce(&mut SharedContext<'_>) -> Result<Pulled>,
        finish_output: impl FnOnce(Option<PulledOutput>, &mut FrameContext<'_>) -> Result<T>,
    ) -> (Result<M::Outcome<T>>, Option<HeldJobs>) {
        if let Some(error) = self.wgpu.device_lost_error() {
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

        let (result, held) = self.pull_in_frame::<M, T>(variables, profiling, pull, finish_output);
        // Catch errors produced during this frame's execution (e.g. invalid pipeline in a draw call).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return (Err(error), Some(held));
        }
        (result, Some(held))
    }

    /// Runs `pull` in a frame of its own, then trims the store to its caps.
    /// What became of each op goes to the profiler, when there is one.
    fn pull_in_frame<M: EvaluationMode, T>(
        &mut self,
        variables: &dyn VariableStore,
        PullProfiling { kind, mut profiler }: PullProfiling<'_>,
        pull: impl FnOnce(&mut SharedContext<'_>) -> Result<Pulled>,
        finish_output: impl FnOnce(Option<PulledOutput>, &mut FrameContext<'_>) -> Result<T>,
    ) -> (Result<M::Outcome<T>>, HeldJobs) {
        let timer = profiler
            .as_deref_mut()
            .and_then(|profiler| profiler.start_gpu_timing(&self.wgpu.gpu, &self.store));
        let mut finished_timer = None;
        // Opens or closes the audio input as the leases say; what an open
        // one went through, logged; reconnected if lost.
        self.audio.poll();

        self.pull_count += 1;
        self.store.begin_pull(PullId(self.pull_count));
        let mut held = HashMap::new();
        let mut op_samples = profiler.is_some().then(OpSamples::default);
        let started = profiler.is_some().then(web_time::Instant::now);
        let result = self.in_frame(|runtime, frame| {
            frame.start_timing(timer);
            let jobs = PullJobs::new(&runtime.jobs, &*runtime.spawner, M::KIND);
            let pulled = pull(&mut SharedContext {
                gpu: &runtime.wgpu.gpu,
                variables,
                frame,
                store: &runtime.store,
                audio_capture: runtime.audio.capture(),
                files: &runtime.files,
                jobs: &jobs,
                op_samples: op_samples.as_mut(),
            });
            let loading = jobs.is_loading();
            held = jobs.into_held();
            let (output, pending) = match pulled? {
                Pulled::Ready(output) => (output, false),
                Pulled::Pending => (None, true),
            };
            let outcome = M::outcome(pending, loading, &held, || {
                finish_output(output, &mut runtime.frame_context(frame))
            });
            finished_timer = frame.finish_timing();
            outcome
        });
        if let (Some(profiler), Some(mut op_samples), Some(started)) =
            (profiler, op_samples, started)
        {
            // Not after a failed frame: its timestamps may never have been
            // resolved, and the slot holds an earlier pull's.
            let (gpu_time, timer) = match finished_timer.filter(|_| result.is_ok()) {
                Some(timer) if timer.timed_any_pass() => (PullGpuTime::Awaiting, Some(timer)),
                // No pass, no GPU time: known at once.
                Some(_) => {
                    for sample in &mut op_samples.samples {
                        sample.gpu_time = Some(Duration::ZERO);
                    }
                    (PullGpuTime::Timed(Duration::ZERO), None)
                }
                None => (PullGpuTime::Untimed, None),
            };
            let failed = result.as_ref().err();
            let index = profiler.record(kind, failed, op_samples, started.elapsed(), gpu_time);
            if let Some(timer) = timer {
                profiler.read_back_timestamps(timer, index, kind);
            }
        }
        // A pull that fails still published what it ran.
        let caps = self
            .memory_budget
            .caps(&self.wgpu.gpu.adapter, self.store.bytes_in_use());
        self.store.trim(caps);
        (result, held)
    }
}

/// Whether a pull is measured, and as which kind: what goes with it to the
/// frame that runs it.
struct PullProfiling<'a> {
    kind: PullKind,
    profiler: Option<&'a mut OpProfiler>,
}
