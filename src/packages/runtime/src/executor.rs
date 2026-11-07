use crate::audio::{AudioDeviceInfo, AudioService};
use crate::flat_color_library::FlatColorLibrary;
use crate::gpu::frame_encoder::STAGING_CHUNK_SIZE;
use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::TexturePool;
use crate::gpu::wgpu_context::GpuDevice;
use crate::graph::*;
use crate::image_data::ImageData;
use crate::output::*;
use crate::prelude::*;
use crate::runtime_handle::RuntimeHandle;
use crate::simulation::{DeviceLost, Simulation};
use derivative::Derivative;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::path::{Path, PathBuf};
use std::time::Duration;
use utils::ImageSize;
use values::prelude::*;
use variables::prelude::*;
use wgpu::util::StagingBelt;

/// What every simulation shares: the GPU device and the caches on it, the
/// audio input. Holds no function of its own - each caller owns its
/// [`Simulation`]s and runs them through here (`216-Shared Runtime and
/// Simulation.md`). See the vault's `Runtime.md`.
#[derive(Derivative)]
#[derivative(Debug)]
pub struct Runtime {
    wgpu: WgpuContext,
    window_output: Option<WindowOutput>,
    texture_pool: TexturePool,
    flat_colors: FlatColorLibrary,
    mipmap_generator: MipmapGenerator,
    blitter_cache: BlitterCache,
    audio: AudioService,
    /// The staging memory uploads go through, lent to each frame's encoder:
    /// `None` while a frame holds it.
    staging_belt: Option<StagingBelt>,
    /// How many pulls ran: what the next pull's `PullId` is.
    pull_count: u64,
    // TODO(Runtime) osc_manager
    /// What a relative file path resolves against. `None`: the working
    /// directory.
    files_root: Option<PathBuf>,
}

impl Runtime {
    pub fn new<W>(window: W, window_size: ImageSize) -> Result<Self>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        // TODO(Runtime) we shouldn't depend on the window like that
        // TODO(Web) a browser can't block on the adapter and device requests:
        // constructing a `Runtime` has to become async.
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(Web): a browser cannot block on the GPU requests"
        )]
        let wgpu = {
            pollster::block_on(WgpuContext::new(window, window_size))? // TODO(Runtime) instead of pollster, reuse the tokio runtime?
        };
        let window_output = Some(WindowOutput::new(&wgpu)?);
        Ok(Self::create(wgpu, window_output))
    }

    /// Create a headless Runtime without a window surface.
    pub fn new_headless() -> Result<Self> {
        #[allow(clippy::disallowed_methods, reason = "TODO(Web): see `new`")]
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
            texture_pool: TexturePool::default(),
            flat_colors: FlatColorLibrary::default(),
            mipmap_generator: MipmapGenerator::default(),
            blitter_cache: BlitterCache::default(),
            audio: AudioService::new(),
            pull_count: 0,
            files_root: None,
        }
    }

    /// What the files a graph reads by a relative path are relative to: the
    /// project's folder in the editor, the package's in the Player. Cheap
    /// when it doesn't change.
    pub fn set_files_root(&mut self, root: &Path) {
        if self.files_root.as_deref() != Some(root) {
            self.files_root = Some(root.to_owned());
        }
    }

    /// Instantiates `desc` into a simulation of its own, for the caller to
    /// step and render, on this thread. [`Self::handle`] does the same from
    /// a worker.
    pub fn simulate(&self, desc: &RtFunctionDesc) -> Result<Simulation> {
        self.handle().simulate(desc)
    }

    /// What instantiating a simulation needs, clonable to any thread.
    pub fn handle(&self) -> RuntimeHandle {
        RuntimeHandle::new(self.wgpu.gpu.clone(), self.audio.leaser())
    }

    /// Drops the texture pool and the other GPU-tied caches: for fair
    /// benchmarking, or to rebuild a runtime a caller panicked while holding.
    /// See `29-Snapshot Test Infrastructure.md` and `72-Benchmark Cache Reset.md`.
    ///
    /// `flat_colors` is included on purpose: its cached `ImageData`s hold
    /// uploaded textures (`ImageData::gpu_cache`) that would otherwise survive
    /// across benchmark runs. Keeping them alive makes the first test to use
    /// each one pay the upload cost while later tests don't, contaminating
    /// cross-test comparisons. Cold caches per test keeps every benchmark
    /// run apples-to-apples. When adding a new GPU-tied cache field on
    /// Runtime, add it here too.
    pub fn clear_gpu_caches(&mut self) {
        self.texture_pool.clear();
        self.flat_colors = FlatColorLibrary::default();
        self.mipmap_generator = MipmapGenerator::default();
        self.blitter_cache = BlitterCache::default();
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

    pub fn resize(&mut self, new_window_size: ImageSize) {
        self.wgpu.resize(new_window_size);
        self.texture_pool.clear(); // We probably won't need any of those textures at the old resolution anymore
    }

    /// Runs `callback` in its own GPU error scopes, so what the GPU refuses
    /// during it fails it, rather than whatever reads the uncaptured errors
    /// next - the live frame. For work an app runs between its frames: a
    /// background job's GPU step.
    pub fn catch_errors<T>(
        &mut self,
        what_failed: &str,
        callback: impl FnOnce(&mut Runtime) -> T,
    ) -> Result<T> {
        let gpu = self.wgpu.gpu.clone();
        gpu.catch_errors(what_failed, || callback(self))
    }

    // TODO(Runtime) we should not expose wgpu
    pub fn gpu(&self) -> &GpuDevice {
        &self.wgpu.gpu
    }

    pub fn texture_pool_mut(&mut self) -> &mut TexturePool {
        &mut self.texture_pool
    }

    pub fn mipmap_generator_mut(&mut self) -> &mut MipmapGenerator {
        &mut self.mipmap_generator
    }

    /// GPU work between pulls - an upload, a resize, a readback - recorded
    /// into a frame encoder of its own and submitted after `work`.
    pub fn with_frame<T>(
        &mut self,
        work: impl FnOnce(&mut TextureContext<'_>) -> Result<T>,
    ) -> Result<T> {
        let mut frame = FrameEncoder::new(self.wgpu.gpu.clone(), self.take_belt()?);
        let result = work(&mut TextureContext {
            gpu: &self.wgpu.gpu,
            texture_pool: &mut self.texture_pool,
            mipmap_generator: &mut self.mipmap_generator,
            blitter_cache: &mut self.blitter_cache,
            frame: &mut frame,
        });
        let flushed = frame.flush();
        self.staging_belt = Some(frame.into_belt());
        let value = result?;
        flushed?;
        Ok(value)
    }

    fn take_belt(&mut self) -> Result<StagingBelt> {
        self.staging_belt
            .take()
            .internal_context("a frame is already in flight on this runtime")
    }

    pub fn as_gpu_texture(
        &mut self,
        image_data: &ImageData,
    ) -> Result<crate::gpu::texture_pool::PooledTexture> {
        self.with_frame(|ctx| image_data.as_gpu_texture(ctx))
    }

    pub fn resize_image(
        &mut self,
        image_data: &ImageData,
        target_size: ImageSize,
        behaviour: crate::operations::prelude::ResizeBehaviour,
    ) -> Result<ImageData> {
        self.with_frame(|ctx| image_data.resized(target_size, behaviour, ctx))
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
    ) -> Result<crate::image_data::PendingReadback> {
        self.with_frame(|ctx| image_data.submit_readback(ctx))
    }

    /// Always go through this accessor instead of constructing a `TextureBlitter`
    /// directly - compiling the blit shader and pipeline is expensive, so they are cached.
    pub fn get_or_create_blitter(&mut self, format: wgpu::TextureFormat) -> Arc<TextureBlitter> {
        self.blitter_cache
            .get_or_create(&self.wgpu.gpu.device, format)
    }

    // See `27-Wgpu Error Handling.md`
    fn recover_from_device_loss(&mut self) -> Result<()> {
        self.wgpu.recreate_device()?;
        if self.wgpu.surface.is_some() {
            self.window_output = Some(WindowOutput::new(&self.wgpu)?);
        }
        self.clear_gpu_caches();
        Ok(())
    }

    /// Renders one frame of `simulation`. Does NOT present to a window or
    /// update time - the caller controls time explicitly
    /// (`Simulation::step`). See `32-Device Loss Check in render().md`.
    pub fn render(
        &mut self,
        simulation: &mut Simulation,
        variables: &dyn VariableStore,
        render_size: ImageSize,
    ) -> Result<ImageData> {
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
        let fitted =
            self.execute(
                simulation,
                variables,
                Some(render_size),
                |output, ctx| match output {
                    Some(Data::Image(image_data)) => Ok(Some(image_data.resized(
                        render_size,
                        fit_to_render_size,
                        ctx,
                    )?)),
                    Some(_) => Err(internal_error!("Output node should produce an Image")),
                    None => Ok(None),
                },
            )?;
        match fitted {
            Some(image) => Ok(image),
            // HACK: a graph with no output node has no image to return, so we return a
            // transparent image at render_size just to satisfy the requested dimensions.
            // The no-output-image case needs a proper design at some point.
            None => Ok(self.flat_colors.get(0., 0., 0., 0., render_size)),
        }
    }

    /// Runs a graph whose output is a CPU value rather than an image, and so has
    /// no render size at all - a graph that asks for one is an error, not a graph
    /// handed a made-up size. `None` when the graph has no output node.
    pub fn execute_value(
        &mut self,
        simulation: &mut Simulation,
        variables: &dyn VariableStore,
    ) -> Result<Option<Value>> {
        match self.execute(simulation, variables, None, |output, _| Ok(output))? {
            Some(Data::Value(value)) => Ok(Some(value)),
            Some(_) => Err(internal_error!("Output node should produce a Value")),
            None => Ok(None),
        }
    }

    /// Downloads from GPU if the ImageData only has a GPU texture.
    pub fn to_cpu_image_rgba8(&mut self, image_data: &ImageData) -> Result<image::RgbaImage> {
        self.with_frame(|ctx| image_data.to_cpu_image_rgba8(ctx))
    }

    /// Executes the graph, bracketed by the device-loss and uncaptured-error
    /// checks every frame needs. See `32-Device Loss Check in render().md`.
    /// `then` runs on the output (`None` for a side-effect-only graph, with
    /// no output node) inside the same frame, before its one submit: what
    /// the boundary does to the output - fitting it to the render size - is
    /// GPU work of the frame too.
    fn execute<T>(
        &mut self,
        simulation: &mut Simulation,
        variables: &dyn VariableStore,
        render_size: Option<ImageSize>,
        then: impl FnOnce(Option<Data>, &mut TextureContext<'_>) -> Result<T>,
    ) -> Result<T> {
        if let Some(error) = self.wgpu.take_device_lost_error() {
            self.recover_from_device_loss()?;
            return Err(error.attach(DeviceLost));
        }
        if simulation.generation != self.wgpu.gpu.generation {
            return Err(internal_error!(
                "the simulation was built for a GPU device that was lost since: instantiate it again"
            )
            .attach(DeviceLost));
        }
        // Catch errors left over from a previous frame (e.g. async validation errors
        // produced after the previous render() returned).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return Err(error);
        }

        let result = self.execute_graph(simulation, variables, render_size, then)?;

        // Catch errors produced during this frame's execution (e.g. invalid pipeline in a draw call).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return Err(error);
        }
        Ok(result)
    }

    fn execute_graph<T>(
        &mut self,
        simulation: &mut Simulation,
        variables: &dyn VariableStore,
        render_size: Option<ImageSize>,
        then: impl FnOnce(Option<Data>, &mut TextureContext<'_>) -> Result<T>,
    ) -> Result<T> {
        // Opens or closes the audio input as the leases say; what an open
        // one went through, logged; reconnected if lost.
        self.audio.poll();

        self.pull_count += 1;
        let mut frame = FrameEncoder::new(self.wgpu.gpu.clone(), self.take_belt()?);
        let result = (|| {
            let mut shared = SharedContext {
                gpu: &self.wgpu.gpu,
                pull: PullId(self.pull_count),
                variables,
                render_size,
                frame: &mut frame,
                texture_pool: &mut self.texture_pool,
                flat_colors: &mut self.flat_colors,
                mipmap_generator: &mut self.mipmap_generator,
                blitter_cache: &mut self.blitter_cache,
                audio_capture: self.audio.capture(),
                files_root: self.files_root.as_deref(),
            };
            simulation.function.execute(&[], &mut shared)?;
            then(
                simulation.function.output_data(),
                &mut TextureContext {
                    gpu: &self.wgpu.gpu,
                    texture_pool: &mut self.texture_pool,
                    mipmap_generator: &mut self.mipmap_generator,
                    blitter_cache: &mut self.blitter_cache,
                    frame: &mut frame,
                },
            )
        })();
        let flushed = frame.flush();
        self.staging_belt = Some(frame.into_belt());
        let value = result?;
        flushed?;

        self.flat_colors.maybe_cleanup();
        Ok(value)
    }
}

pub(crate) fn max_audio_input_duration(desc: &RtFunctionDesc) -> Option<Duration> {
    desc.operations
        .iter()
        .filter_map(operation_audio_input_duration)
        .max()
}

fn operation_audio_input_duration(operation: &OperationDesc) -> Option<Duration> {
    match operation {
        OperationDesc::AudioInput(audio) => Some(audio.input_duration),
        // Recurse into nested sequences (alternative scenes / per-channel inner).
        OperationDesc::Switcher(switcher) => switcher
            .scenes
            .iter()
            .filter_map(max_audio_input_duration)
            .max(),
        OperationDesc::PerChannel(per_channel) => max_audio_input_duration(&per_channel.inner),
        OperationDesc::FrameHistoryRead(read) => max_audio_input_duration(&read.fallback),
        OperationDesc::FrameHistoryWrite(_)
        | OperationDesc::RenderPass(_)
        | OperationDesc::ComputePass(_)
        | OperationDesc::ShaderModule(_)
        | OperationDesc::BindGroupLayout(_)
        | OperationDesc::BindGroup(_)
        | OperationDesc::Sampler(_)
        | OperationDesc::RenderPipeline(_)
        | OperationDesc::ComputePipeline(_)
        | OperationDesc::FlatColorImage(_)
        | OperationDesc::UninitializedDepth(_)
        | OperationDesc::UninitializedImage(_)
        | OperationDesc::ColorAttachment(_)
        | OperationDesc::DepthStencilAttachment(_)
        | OperationDesc::LoadFile(_)
        | OperationDesc::EmbeddedFile(_)
        | OperationDesc::DecodeImage(_)
        | OperationDesc::VertexBuffer(_)
        | OperationDesc::IndexBuffer(_)
        | OperationDesc::UniformBuffer(_)
        | OperationDesc::MathExpression(_)
        | OperationDesc::FloatToText(_)
        | OperationDesc::TextTemplate(_)
        | OperationDesc::ResizeImage(_)
        | OperationDesc::ImageSize(_)
        | OperationDesc::ImageSizeComponent(_)
        | OperationDesc::ImageSizeFromComponents(_)
        | OperationDesc::MultiChannelBufferToImage(_)
        | OperationDesc::Convert(_)
        | OperationDesc::ConvertTimeToFloat(_)
        | OperationDesc::ConvertFloatToInt(_)
        | OperationDesc::OrbitCamera(_)
        | OperationDesc::Fft(_)
        | OperationDesc::AudioVolume(_)
        | OperationDesc::PlainTextToRichText(_)
        | OperationDesc::MarkdownToRichText(_)
        | OperationDesc::AnimateTextFall(_)
        | OperationDesc::AnimateTextRotate(_)
        | OperationDesc::AnimateTextScale(_)
        | OperationDesc::VideoPlayer(_)
        | OperationDesc::ParseFont(_)
        | OperationDesc::ParseString(_)
        | OperationDesc::ShapeText(_)
        | OperationDesc::GenerateGlyphAtlas(_)
        | OperationDesc::TextMesher(_) => None,
    }
}
