use crate::Clock;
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
use crate::image_data::{ImageData, PendingImageReadback};
use crate::jobs::{EvaluationMode, HeldJobs, InlineSpawn, JobTable, Live, PullJobs, Spawn};
use crate::op_profiler::{OpProfiler, OpSamples, PullGpuTime};
use crate::output::*;
use crate::prelude::*;
use crate::runtime_handle::RuntimeHandle;
use crate::simulation::{DeviceLost, Simulation};
use crate::tables::AuthoredTables;
use crate::value_store::ValueStore;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use slots::InheritedRole;
use slots::prelude::*;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::time::SystemTime;
use utils::ImageSize;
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

/// What the driver gives for each parameter the entry function reads: asked
/// once per parameter, so a scene reading no render size is never given
/// one. Each driver answers every inherited role, giving an error for one it
/// has no value of (`249-Role Parameters.md`), and the root's own inputs, if
/// it built a root with some (a test gives some; the editor gives none).
pub type ArgumentProvider<'a> = &'a dyn Fn(EntryParameter<'_>) -> Result<Value>;

/// A parameter of the entry function, as its driver is asked for it.
#[derive(Debug, Clone, Copy)]
pub enum EntryParameter<'a> {
    /// The one playing this inherited role.
    Role(&'a InheritedRole),
    /// The one reading the input of this name, playing no inherited role:
    /// an input of the root itself, which only the driver that built the
    /// root knows.
    Input(&'a str),
}

/// The arguments of a driver giving `roles` alone, whose root has no inputs
/// of its own: the editor's preview, an export.
pub fn roles_only(
    roles: impl Fn(&InheritedRole) -> Result<Value>,
) -> impl Fn(EntryParameter<'_>) -> Result<Value> {
    move |parameter| match parameter {
        EntryParameter::Role(role) => roles(role),
        EntryParameter::Input(name) => Err(internal_error!(
            "the root's input '{name}' plays no inherited role, so no driver giving roles alone can give it"
        )),
    }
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
    /// files root, a path a stored value or a pin gives included: resolved, with
    /// when it was last read. A file changed since is to be said changed
    /// ([`Self::files_changed`]).
    pub fn files_read(&self) -> Vec<(PathBuf, SystemTime)> {
        self.files.read()
    }

    /// Moves when [`Self::files_read`] gains a file.
    pub fn files_read_revision(&self) -> u64 {
        self.files.read_revision()
    }

    /// Instantiates `executable` into a simulation of its own, for the caller to
    /// step and render, on this thread. [`Self::handle`] does the same from
    /// a worker.
    pub fn instantiate(&self, executable: Arc<Executable>) -> Result<Simulation> {
        self.handle().instantiate(executable)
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

    /// Slow - it enumerates the devices: never on the UI thread.
    pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>> {
        AudioService::list_devices()
    }

    /// `None` with no audio input open, or while it is disconnected.
    pub fn audio_device_name(&self) -> Option<&str> {
        self.audio.device_name()
    }

    /// Starts opening `device`, through the spawner, in place of the one
    /// open. Only has effect while some simulation needs audio; why it
    /// fails is [`Self::audio_failure`].
    pub fn set_audio_device(&mut self, device: &AudioDeviceInfo) {
        self.audio.set_device(device, &*self.spawner);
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

    /// What the GPU refused outside any error scope since the last time it was taken.
    #[cfg(test)]
    pub(crate) fn take_uncaptured_error(&self) -> Option<Error> {
        self.wgpu.take_uncaptured_error()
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

    /// Delivers what the GPU has finished since the last call: the map
    /// callback a `PendingImageReadback` waits on. Once per frame, by the thread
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

    /// Non-blocking: the returned `PendingImageReadback` is awaited later, or
    /// waited for with `wait_and_read`.
    pub fn submit_image_readback(
        &mut self,
        image_data: &ImageData,
    ) -> Result<PendingImageReadback> {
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

    /// Runs what moves the simulation - its sinks, a switcher's selection -
    /// and its output, given what `arguments` gives (the frame of the clock its
    /// driver runs it on, `Clock`), which a render given the same then finds
    /// done. The one call that changes a simulation: once per frame, before
    /// rendering it. It begins by applying the values written to the
    /// simulation since its last step (`ValueStore::set`), which its renders
    /// read until the next one. Under [`crate::Await`], a step after one that was
    /// pending finishes it instead, so its driver gives the same frame again
    /// (`M::is_pending`). With a `profiler`, what became of each op is
    /// measured into it. See `223-Step and Render.md`.
    #[instrument(skip_all)]
    pub fn step<M: EvaluationMode>(
        &mut self,
        simulation: &mut Simulation,
        arguments: ArgumentProvider<'_>,
        profiler: Option<&mut OpProfiler>,
    ) -> Result<M::Outcome<()>> {
        let begins = !simulation.unfinished_step;
        if begins {
            // A failed step leaves no warning of the last one standing.
            simulation.warnings.clear();
            simulation.values.apply_queued_writes();
            self.store.begin_step();
        }
        let generation = simulation.generation;
        let (evaluation, held) = {
            let Simulation {
                loaded,
                state,
                warnings,
                tables,
                values,
                ..
            } = &mut *simulation;
            self.checked_pull::<M, ()>(
                generation,
                values,
                tables,
                PullProfiling {
                    kind: PullKind::Step,
                    profiler,
                },
                |shared| {
                    if begins {
                        state.begin_step();
                    }
                    loaded.step_entry(state, arguments, shared)
                },
                |outputs, raised| {
                    *warnings = deduplicated(
                        (outputs.into_iter().flatten())
                            .flat_map(|output| output.warnings)
                            .chain(raised)
                            .collect(),
                    );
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

    /// What a live driver does each frame before rendering `simulation`: steps it on `clock` - the
    /// frame `arguments` answers the clock roles from - unless its last step ran on that clock
    /// already, a paused driver's frame. Then it only applies the values written since, so an edit
    /// shows, a trigger waiting for the next step, as do the events the last step triggered
    /// (`ValueStore::apply_queued_writes_but_triggers`). A simulation never stepped, instantiated
    /// or restarted since, steps. Returns the clock its renders read until the next frame:
    /// `clock`, or held, `clock` with its jump told already ([`Clock::held`]).
    // TODO(Perf) A held frame renders an identical image every frame: it could keep the last
    // image and render again only on a value write, a change of the roles (the size, the plot
    // view, a jump), a compile or a reset, or a Loading evaluation. The audio input and the date
    // move while paused (the `TODO(Time)`s where the editor reads them), so they would have to
    // count as changes.
    pub fn advance_to(
        &mut self,
        simulation: &mut Simulation,
        clock: Clock,
        arguments: ArgumentProvider<'_>,
        profiler: Option<&mut OpProfiler>,
    ) -> Result<Clock> {
        if simulation.stepped_on == Some(clock) {
            simulation.values.apply_queued_writes_but_triggers();
            return Ok(clock.held());
        }
        self.step::<Live>(simulation, arguments, profiler)?;
        simulation.stepped_on = Some(clock);
        Ok(clock)
    }

    /// Renders `simulation` as its last step left it - its values as that
    /// step applied them: a write since waits for the next step - given what
    /// `arguments` gives (an export answers the render size with its own):
    /// its outputs as they are, in order, each image of a root graph fitted
    /// to the render size by the graph itself
    /// (`253-Root Fitted to the Render Size.md`) - none for a graph with no
    /// output - or, [`crate::LiveEvaluation::Loading`], none to show yet. What degrades the
    /// render is dropped: the warnings shown are the step's
    /// (`Simulation::warnings`). Publishes no op output, and what it changes
    /// - an upload published, an op's state behind its lock (a video
    /// decoder's cursor), the working set, the jobs it starts - is keyed by
    /// content: an export at another size between two frames leaves the next
    /// frame as it would have been. Does NOT present to a window. The jobs
    /// it asks for are held by the simulation until its next step. See
    /// `32-Device Loss Check in render().md` and `223-Step and Render.md`.
    #[instrument(skip_all)]
    pub fn render<M: EvaluationMode>(
        &mut self,
        simulation: &Simulation,
        arguments: ArgumentProvider<'_>,
        profiler: Option<&mut OpProfiler>,
    ) -> Result<M::Outcome<Vec<Data>>> {
        let (evaluation, held) = self.checked_pull::<M, Vec<Data>>(
            simulation.generation,
            &simulation.values,
            &simulation.tables,
            PullProfiling {
                kind: PullKind::Render,
                profiler,
            },
            |shared| {
                simulation
                    .loaded
                    .render_entry(&simulation.state, arguments, shared)
            },
            // What degrades a render is dropped: see above.
            |outputs, _| {
                outputs
                    .into_iter()
                    .map(|output| {
                        output
                            .map(|output| output.data.data)
                            .internal_context("the entry left one of its outputs uncomputed")
                    })
                    .collect()
            },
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
    /// `finish_outputs` runs on the outputs (none for a side-effect-only
    /// graph, with no output) and the warnings the pull raised
    /// (`Pulled::Ready`). Returns the jobs the pull
    /// holds, for the simulation to hold: `None` when no pull ran, which
    /// leaves what the simulation holds as it is.
    fn checked_pull<M: EvaluationMode, T>(
        &mut self,
        generation: DeviceGeneration,
        values: &ValueStore,
        tables: &AuthoredTables,
        profiling: PullProfiling<'_>,
        pull: impl FnOnce(&mut SharedContext<'_>) -> Result<Pulled>,
        finish_outputs: impl FnOnce(Vec<Option<PulledOutput>>, Vec<Error>) -> Result<T>,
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

        let (result, held) =
            self.pull_in_frame::<M, T>(values, tables, profiling, pull, finish_outputs);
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
        values: &ValueStore,
        tables: &AuthoredTables,
        PullProfiling { kind, mut profiler }: PullProfiling<'_>,
        pull: impl FnOnce(&mut SharedContext<'_>) -> Result<Pulled>,
        finish_outputs: impl FnOnce(Vec<Option<PulledOutput>>, Vec<Error>) -> Result<T>,
    ) -> (Result<M::Outcome<T>>, HeldJobs) {
        let timer = profiler
            .as_deref_mut()
            .and_then(|profiler| profiler.start_gpu_timing(&self.wgpu.gpu, &self.store));
        let mut finished_timer = None;
        // Opens or closes the audio input as the leases say, in a job; what
        // an open one went through, logged; reopened if lost.
        self.audio.poll(&*self.spawner);

        self.pull_count += 1;
        self.store.begin_pull(PullId(self.pull_count));
        let mut held = HashMap::new();
        let mut op_samples = profiler.is_some().then(OpSamples::default);
        let started = profiler.is_some().then(web_time::Instant::now);
        let caps = self
            .memory_budget
            .caps(&self.wgpu.gpu.adapter, self.store.bytes_in_use());
        self.store.set_vram_cap(caps.vram);
        let result = self.in_frame(|runtime, frame| {
            frame.start_timing(timer);
            let jobs = PullJobs::new(&runtime.jobs, &*runtime.spawner, M::KIND);
            let pulled = pull(&mut SharedContext {
                gpu: &runtime.wgpu.gpu,
                values,
                frame,
                store: &runtime.store,
                audio_capture: runtime.audio.capture(),
                files: &runtime.files,
                tables,
                jobs: &jobs,
                op_samples: op_samples.as_mut(),
            });
            let loading = jobs.is_loading();
            held = jobs.into_held();
            let (outputs, warnings, pending) = match pulled? {
                Pulled::Ready { outputs, warnings } => (outputs, warnings, false),
                Pulled::Pending => (Vec::new(), Vec::new(), true),
            };
            let outcome = M::outcome(pending, loading, &held, || {
                finish_outputs(outputs, warnings)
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
                Some(timer) if timer.opened_any_pass() => (PullGpuTime::Awaiting, Some(timer)),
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
