use crate::audio::AudioCapture;
use crate::audio::AudioDeviceInfo;
use crate::flat_color_library::FlatColorLibrary;
use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::TexturePool;
use crate::gpu::wgpu_context::catch_device_errors;
use crate::graph::*;
use crate::image_data::ImageData;
use crate::output::*;
use crate::prelude::*;
use derivative::Derivative;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::path::{Path, PathBuf};
use std::time::Duration;
use utils::ImageSize;
use values::prelude::*;
use variables::prelude::*;
use web_time::Instant;

#[derive(Derivative)]
#[derivative(Debug)]
pub struct Runtime {
    sequence: RtFunction,
    wgpu: WgpuContext,
    window_output: Option<WindowOutput>,
    texture_pool: TexturePool,
    flat_colors: FlatColorLibrary,
    mipmap_generator: MipmapGenerator,
    blitter_cache: BlitterCache,
    audio_capture: Option<AudioCapture>,
    /// Why the audio input could not be opened, until it is.
    audio_open_failure: Option<Error>,
    /// Max input_duration across all audio nodes in the current graph.
    audio_duration: Option<Duration>,
    // TODO(Runtime) osc_manager
    last_update_instant: Option<Instant>,
    /// Set when `sequence` was emptied behind its owner's back, until
    /// `take_function_dropped` reads it.
    function_dropped: bool,
    /// What a relative file path resolves against. `None`: the working
    /// directory.
    files_root: Option<PathBuf>,
}

impl Runtime {
    pub fn new<W>(window: W, window_size: ImageSize) -> Self
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        // TODO(Runtime) we shouldn't depend on the window like that
        // TODO(Web) a browser can't block on the adapter and device requests:
        // constructing a `Runtime` has to become async.
        #[allow(clippy::disallowed_methods)]
        let wgpu = {
            pollster::block_on(WgpuContext::new(window, window_size)) // TODO(Runtime) instead of pollster, reuse the tokio runtime?
        };
        let window_output = Some(WindowOutput::new(&wgpu));
        Self::create(wgpu, window_output)
    }

    /// Create a headless Runtime without a window surface.
    pub fn new_headless() -> Self {
        #[allow(clippy::disallowed_methods)] // TODO(Web) see `new`
        let wgpu = pollster::block_on(WgpuContext::new_headless());
        Self::create(wgpu, None)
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
            sequence: RtFunction::empty(),
            wgpu,
            window_output,
            texture_pool: TexturePool::default(),
            flat_colors: FlatColorLibrary::default(),
            mipmap_generator: MipmapGenerator::default(),
            blitter_cache: BlitterCache::default(),
            audio_capture: None,
            audio_open_failure: None,
            audio_duration: None,
            last_update_instant: None,
            function_dropped: false,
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

    /// Reuses the existing wgpu context. If `reset_gpu_caches` is true, also drops the texture
    /// pool and the other GPU-tied caches, for fair benchmarking.
    /// See `29-Snapshot Test Infrastructure.md`.
    pub fn reset(&mut self, reset_gpu_caches: bool) {
        self.sequence = RtFunction::empty(); // TODO(Runtime) should be set to None
        self.function_dropped = true;
        self.last_update_instant = None;
        if reset_gpu_caches {
            self.clear_gpu_caches();
        }
    }

    /// Drop every cache and registry whose contents reference the wgpu device
    /// (because the device was lost, or because we're starting fresh).
    /// When adding a new GPU-tied cache field on Runtime, add it here too.
    ///
    /// `flat_colors` is included on purpose: its cached `ImageData`s hold
    /// uploaded textures (`ImageData::gpu_cache`) that would otherwise survive
    /// across benchmark runs. Keeping them alive makes the first test to use
    /// each one pay the upload cost while later tests don't, contaminating
    /// cross-test comparisons.
    /// Cold caches per test keeps every benchmark run apples-to-apples.
    /// See `72-Benchmark Cache Reset.md`.
    fn clear_gpu_caches(&mut self) {
        self.texture_pool.clear();
        self.flat_colors = FlatColorLibrary::default();
        self.mipmap_generator = MipmapGenerator::default();
        self.blitter_cache = BlitterCache::default();
    }

    pub fn list_audio_devices() -> Result<Vec<AudioDeviceInfo>> {
        AudioCapture::list_input_devices()
    }

    /// `None` with no audio input open, or while it is disconnected.
    pub fn audio_device_name(&self) -> Result<Option<String>> {
        match &self.audio_capture {
            Some(capture) => capture.current_device_name(),
            None => Ok(None),
        }
    }

    /// Only has effect if the current graph needs audio (a capture is active).
    pub fn set_audio_device(&mut self, device: &AudioDeviceInfo) -> Result<()> {
        let Some(duration) = self.audio_duration else {
            return Ok(());
        };
        self.audio_capture = Some(AudioCapture::new_from_device_info(device, duration)?);
        self.audio_open_failure = None;
        Ok(())
    }

    /// Why the audio input the graph needs is not working, while it isn't:
    /// it could not be opened, or it stopped. An ongoing condition, for the
    /// app to show until it clears.
    pub fn audio_failure(&self) -> Option<Error> {
        self.audio_open_failure
            .clone()
            .or_else(|| self.audio_capture.as_ref()?.failure())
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
        let device = self.wgpu.device.clone();
        catch_device_errors(&device, what_failed, || callback(self))
    }

    // TODO(Runtime) we should not expose wgpu
    pub fn wgpu(&self) -> &WgpuContext {
        &self.wgpu
    }

    pub fn texture_pool_mut(&mut self) -> &mut TexturePool {
        &mut self.texture_pool
    }

    pub fn mipmap_generator_mut(&mut self) -> &mut MipmapGenerator {
        &mut self.mipmap_generator
    }

    pub fn texture_context(&mut self) -> TextureContext<'_> {
        TextureContext {
            wgpu: &self.wgpu,
            texture_pool: &mut self.texture_pool,
            mipmap_generator: &mut self.mipmap_generator,
            blitter_cache: &mut self.blitter_cache,
        }
    }

    pub fn as_gpu_texture(
        &mut self,
        image_data: &ImageData,
    ) -> Result<crate::gpu::texture_pool::PooledTexture> {
        image_data.as_gpu_texture(&mut self.texture_context())
    }

    pub fn resize_image(
        &mut self,
        image_data: &ImageData,
        target_size: ImageSize,
        behaviour: crate::operations::prelude::ResizeBehaviour,
    ) -> Result<ImageData> {
        image_data.resized(target_size, behaviour, &mut self.texture_context())
    }

    /// Delivers what the GPU has finished since the last call: the map
    /// callback a `PendingReadback` waits on. Once per frame, by the thread
    /// that owns the queue. A `queue.submit` delivers too, but a frame whose
    /// output is cached submits nothing, and a readback submitted the frame
    /// before would wait forever (`192-Task System.md`).
    pub fn poll_device(&self) -> Result<()> {
        self.wgpu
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
        image_data.submit_readback(&mut self.texture_context())
    }

    /// Always go through this accessor instead of constructing a `TextureBlitter`
    /// directly - compiling the blit shader and pipeline is expensive, so they are cached.
    pub fn get_or_create_blitter(&mut self, format: wgpu::TextureFormat) -> Arc<TextureBlitter> {
        self.blitter_cache.get_or_create(&self.wgpu.device, format)
    }

    /// What degrades the render right now without failing it: read it every
    /// frame, a warning goes away with its cause.
    pub fn warnings(&self) -> Vec<Error> {
        let mut warnings = Vec::new();
        self.sequence.collect_warnings(&mut warnings);
        warnings
    }

    #[instrument(level = "debug", skip_all)]
    pub fn set_rt_function(&mut self, desc: &RtFunctionDesc) -> Result<()> {
        // The runtime consumes the generated `RtFunctionDesc`; a frontend builds
        // the `IrGraph` that `compiler::ir::codegen` turns into this desc.
        // See `85-IrGraph and OpList.md`.
        self.sequence = RtFunction::new(&self.wgpu, desc)?;
        self.texture_pool.clear(); // Make sure we dont't keep too many textures alive if the new op sequence requires less/different textures than the old one. It's okay to recreate some textures during op sequence creation time, since it should't happen live during a show anyways.

        // Lazy audio activation: open the mic only if the graph needs it.
        // Preallocate the buffer using the actual device sample rate so the first frame has data.
        if let Some(duration) = max_audio_input_duration(desc) {
            self.audio_duration = Some(duration);
            if self.audio_capture.is_none() {
                // TODO(Audio) Opens the device on the UI thread (50-500 ms): an audio service on its own thread should open it, and own reconnecting too.
                // The graph still runs without it, on silence: not a failure
                // of the function, a status of its own (`audio_failure`).
                match AudioCapture::new_default_device(duration) {
                    Ok(capture) => {
                        self.audio_capture = Some(capture);
                        self.audio_open_failure = None;
                    }
                    Err(error) => self.audio_open_failure = Some(error),
                }
            } else if let Some(capture) = &self.audio_capture {
                capture.ensure_buffer_duration(duration);
            }
        } else {
            self.audio_capture = None;
            self.audio_open_failure = None;
            self.audio_duration = None;
        }

        Ok(())
    }

    // See `27-Wgpu Error Handling.md`
    fn recover_from_device_loss(&mut self) -> Result<()> {
        self.wgpu.recreate_device()?;
        if self.wgpu.surface.is_some() {
            self.window_output = Some(WindowOutput::new(&self.wgpu));
        }
        self.clear_gpu_caches();
        self.sequence = RtFunction::empty();
        self.function_dropped = true;
        Ok(())
    }

    /// Whether the function given to `set_rt_function` was dropped since the
    /// last call - by a device loss, by `reset` - so it has to be set again.
    pub fn take_function_dropped(&mut self) -> bool {
        std::mem::take(&mut self.function_dropped)
    }

    /// Does NOT present to a window or update time - the caller controls time explicitly (e.g. by calling `update_variables()`).
    /// See `32-Device Loss Check in render().md`.
    pub fn render(
        &mut self,
        variables: &dyn VariableStore,
        render_size: ImageSize,
    ) -> Result<ImageData> {
        let output = self.execute(variables, Some(render_size))?;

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
        match output {
            Some(Data::Image(image_data)) => {
                image_data.resized(render_size, fit_to_render_size, &mut self.texture_context())
            }
            Some(_) => Err(internal_error!("Output node should produce an Image")),
            // HACK: a graph with no output node has no image to return, so we return a
            // transparent image at render_size just to satisfy the requested dimensions.
            // The no-output-image case needs a proper design at some point.
            None => Ok(self.flat_colors.get(0., 0., 0., 0., render_size)),
        }
    }

    /// Runs a graph whose output is a CPU value rather than an image, and so has
    /// no render size at all - a graph that asks for one is an error, not a graph
    /// handed a made-up size. `None` when the graph has no output node.
    pub fn execute_value(&mut self, variables: &dyn VariableStore) -> Result<Option<Value>> {
        match self.execute(variables, None)? {
            Some(Data::Value(value)) => Ok(Some(value)),
            Some(_) => Err(internal_error!("Output node should produce a Value")),
            None => Ok(None),
        }
    }

    /// Downloads from GPU if the ImageData only has a GPU texture.
    pub fn to_cpu_image_rgba8(&mut self, image_data: &ImageData) -> Result<image::RgbaImage> {
        image_data.to_cpu_image_rgba8(&mut self.texture_context())
    }

    /// Executes the graph, bracketed by the device-loss and uncaptured-error
    /// checks every frame needs. See `32-Device Loss Check in render().md`.
    /// Returns `None` for side-effect-only graphs (no output node).
    fn execute(
        &mut self,
        variables: &dyn VariableStore,
        render_size: Option<ImageSize>,
    ) -> Result<Option<Data>> {
        if let Some(error) = self.wgpu.take_device_lost_error() {
            self.recover_from_device_loss()?;
            return Err(error);
        }
        // Catch errors left over from a previous frame (e.g. async validation errors
        // produced after the previous render() returned).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return Err(error);
        }

        let output = self.execute_graph(variables, render_size)?;

        // Catch errors produced during this frame's execution (e.g. invalid pipeline in a draw call).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return Err(error);
        }
        Ok(output)
    }

    /// Returns `None` for side-effect-only graphs (no output node).
    fn execute_graph(
        &mut self,
        variables: &dyn VariableStore,
        render_size: Option<ImageSize>,
    ) -> Result<Option<Data>> {
        // What the audio input went through, logged; reconnected if lost.
        if let Some(capture) = &mut self.audio_capture {
            capture.poll();
        }

        let mut encoder: Option<wgpu::CommandEncoder> = None;
        let mut shared = SharedContext {
            wgpu: &self.wgpu,
            variables,
            render_size,
            encoder: &mut encoder,
            texture_pool: &mut self.texture_pool,
            flat_colors: &mut self.flat_colors,
            mipmap_generator: &mut self.mipmap_generator,
            blitter_cache: &mut self.blitter_cache,
            audio_capture: self.audio_capture.as_ref(),
            files_root: self.files_root.as_deref(),
        };

        self.sequence.execute(&[], &mut shared)?;

        // Flush any remaining GPU work
        if let Some(encoder) = encoder {
            self.wgpu.submit(encoder)?;
        }

        self.flat_colors.maybe_cleanup();

        Ok(self.sequence.output_data())
    }

    /// Call once per frame, before rendering.
    pub fn update_variables(&mut self, variables: &mut dyn VariableStore) -> Result<()> {
        // See `65-Time and FrameIndex Variable Types.md`.
        let real_delta_time = self.compute_real_delta_time();
        Self::update_time(variables, real_delta_time)?;
        Self::update_frame_index(variables);
        Self::update_date(variables);
        self.sequence.on_before_frame(variables);
        // TODO(Runtime) Event
        Ok(())
    }

    /// Returns 0 on the first call. Result is in nanoseconds.
    fn compute_real_delta_time(&mut self) -> i64 {
        let now = Instant::now();
        let delta_nanos = match self.last_update_instant {
            Some(prev) => (now - prev).as_nanos() as i64,
            None => 0,
        };
        self.last_update_instant = Some(now);
        delta_nanos
    }

    #[instrument(level = "trace", skip_all)]
    fn update_time(
        variables: &mut dyn VariableStore,
        real_delta_time_in_nanoseconds: i64,
    ) -> Result<()> {
        let global_time_speed = match variables.get(VariableIdRef::new(
            crate::system_variables::GLOBAL_TIME_SPEED_ID,
        )) {
            Some(NamedVariable {
                value: ValueWithMetadata::Float(value, _),
                ..
            }) => value.0,
            // The app that owns the blackboard must seed it before driving
            // time, so a missing one is that app's bug, not the user's.
            _ => {
                return Err(internal_error!(
                    "the global_time_speed system variable is missing or not a Float - register it via register_system_variables before updating variables"
                ));
            }
        };

        variables.for_each_mut(&mut |_, named_variable| {
            if let ValueWithMetadata::Time(value, metadata) = &mut named_variable.value {
                // Skip the first increment so the first frame sees time=0 (ISF spec).
                // Also reset by Switcher on scene change.
                if !value.has_been_updated {
                    value.has_been_updated = true;
                    return;
                }
                if metadata.is_paused {
                    // set_time with same value produces delta_time=0
                    let t = value.time_in_nanoseconds_i64();
                    value.set_time_in_nanoseconds_i64(t);
                    return;
                }
                let speed = metadata.speed * global_time_speed;
                let delta_nanos = match metadata.timestep {
                    TimestepMode::Realtime => real_delta_time_in_nanoseconds,
                    TimestepMode::Fixed {
                        nanoseconds_per_step,
                    } => nanoseconds_per_step,
                };
                let scaled_delta_nanos = (delta_nanos as f64 * speed) as i64;
                value.set_time_in_nanoseconds_i64(
                    value.time_in_nanoseconds_i64() + scaled_delta_nanos,
                );
            }
        });
        Ok(())
    }

    fn update_frame_index(variables: &mut dyn VariableStore) {
        variables.for_each_mut(&mut |_, named_variable| {
            if let ValueWithMetadata::FrameIndex(value, metadata) = &mut named_variable.value {
                if !value.has_been_updated {
                    value.has_been_updated = true;
                    return;
                }
                if !metadata.is_paused {
                    value.increment();
                }
            }
        });
    }

    /// Only Date variables with `auto_update` enabled, from the real wall clock -
    /// so shaders see the current date even when simulation time is paused.
    fn update_date(variables: &mut dyn VariableStore) {
        let now = chrono::Local::now();
        let seconds_in_day = chrono::Timelike::num_seconds_from_midnight(&now) as f64
            + chrono::Timelike::nanosecond(&now) as f64 / 1_000_000_000.0;
        let year = chrono::Datelike::year(&now) as f64;
        let month = chrono::Datelike::month(&now) as f64;
        let day = chrono::Datelike::day(&now) as f64;

        variables.for_each_mut(&mut |_, named_variable| {
            if let ValueWithMetadata::Date(value, metadata) = &mut named_variable.value
                && metadata.auto_update
            {
                value.0.x = year;
                value.0.y = month;
                value.0.z = day;
                value.0.w = seconds_in_day;
            }
        });
    }
}

fn max_audio_input_duration(desc: &RtFunctionDesc) -> Option<Duration> {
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
