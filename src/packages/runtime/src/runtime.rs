use crate::audio_capture::AudioCapture;
use crate::audio_capture::AudioDeviceInfo;
use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::TexturePool;
use crate::image_data::ImageData;
use crate::image_library::ImageLibrary;
use crate::output::*;
use crate::prelude::*;
use crate::runtime_graph::*;
use derivative::Derivative;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::time::Duration;
use tracing::debug;
use utils::ImageSize;
use variables::prelude::*;

#[derive(Derivative)]
#[derivative(Debug)]
pub struct Runtime {
    graph: RuntimeGraph,
    wgpu: WgpuContext,
    window_output: Option<WindowOutput>,
    texture_pool: TexturePool,
    image_library: ImageLibrary,
    mipmap_generator: MipmapGenerator,
    sampler_cache: SamplerCache,
    blitter_cache: BlitterCache,
    audio_capture: Option<AudioCapture>,
    /// Max input_duration across all audio nodes in the current graph.
    audio_duration: Option<Duration>,
    // TODO(Runtime) osc_manager
    last_update_instant: Option<std::time::Instant>,
}

impl Runtime {
    pub fn new<W>(window: W, window_size: ImageSize) -> Self
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        // TODO(Runtime) we shouldn't depend on the window like that
        let wgpu = {
            pollster::block_on(WgpuContext::new(window, window_size)) // TODO(Runtime) instead of pollster, reuse the tokio runtime?
        };
        let window_output = Some(WindowOutput::new(&wgpu));
        Self::create(wgpu, window_output)
    }

    /// Create a headless Runtime without a window surface.
    /// Used for offline rendering (e.g. snapshot tests, image export).
    pub fn new_headless() -> Self {
        let wgpu = pollster::block_on(WgpuContext::new_headless());
        Self::create(wgpu, None)
    }

    /// Create a Runtime that shares an existing wgpu device/queue/adapter.
    /// Used to share GPU resources with an external renderer (e.g. Blitz/Vello).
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
            graph: RuntimeGraph::empty(),
            wgpu,
            window_output,
            texture_pool: TexturePool::default(),
            image_library: ImageLibrary::default(),
            mipmap_generator: MipmapGenerator::default(),
            sampler_cache: SamplerCache::default(),
            blitter_cache: BlitterCache::default(),
            audio_capture: None,
            audio_duration: None,
            last_update_instant: None,
        }
    }

    /// Reset the runtime to a clean state, reusing the existing wgpu context.
    /// Clears the graph, variables, caches, and optionally the texture pool
    /// and image library (for fair benchmarking).
    /// See `29-Snapshot Test Infrastructure.md`.
    pub fn reset(&mut self, reset_gpu_caches: bool) {
        self.graph = RuntimeGraph::empty(); // TODO(Runtime) should be set to None
        self.last_update_instant = None;
        if reset_gpu_caches {
            self.clear_gpu_caches();
        }
    }

    /// Drop every cache and registry whose contents reference the wgpu device
    /// (because the device was lost, or because we're starting fresh).
    /// When adding a new GPU-tied cache field on Runtime, add it here too.
    ///
    /// `image_library` is included on purpose: even though it primarily
    /// caches input images, `ImageData::gpu_cache` holds uploaded textures
    /// that would otherwise survive across benchmark runs. Keeping them
    /// alive makes the first test to use each image pay the upload cost
    /// while later tests don't, contaminating cross-test comparisons.
    /// Cold caches per test keeps every benchmark run apples-to-apples.
    /// See `72-Benchmark Cache Reset.md`.
    fn clear_gpu_caches(&mut self) {
        self.texture_pool.clear();
        self.image_library = ImageLibrary::default();
        self.mipmap_generator = MipmapGenerator::default();
        self.sampler_cache = SamplerCache::default();
        self.blitter_cache = BlitterCache::default();
    }

    /// List all available audio input devices.
    pub fn list_audio_devices() -> Vec<AudioDeviceInfo> {
        AudioCapture::list_input_devices()
    }

    /// Get the name of the currently active audio input device.
    pub fn audio_device_name(&self) -> Option<String> {
        self.audio_capture.as_ref()?.current_device_name()
    }

    /// Switch to a specific audio input device.
    /// Only has effect if the current graph needs audio (a capture is active).
    pub fn set_audio_device(&mut self, device: &AudioDeviceInfo) {
        let Some(duration) = self.audio_duration else {
            return;
        };
        match AudioCapture::new_from_device_info(device, duration) {
            Ok(capture) => self.audio_capture = Some(capture),
            Err(err) => debug!("Failed to open audio device '{}': {err}", device.name), // TODO(Audio) should return an error to be logged to the user
        }
    }

    pub fn resize(&mut self, new_window_size: ImageSize) {
        self.wgpu.resize(new_window_size);
        self.texture_pool.clear(); // We probably won't need any of those textures at the old resolution anymore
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

    /// Bundle this runtime's texture-oriented GPU resources for passing to
    /// `ImageData` methods.
    pub fn texture_context(&mut self) -> TextureContext<'_> {
        TextureContext {
            wgpu: &self.wgpu,
            texture_pool: &mut self.texture_pool,
            mipmap_generator: &mut self.mipmap_generator,
            blitter_cache: &mut self.blitter_cache,
        }
    }

    /// Get a GPU texture from an ImageData, using this runtime's GPU resources.
    pub fn as_gpu_texture(
        &mut self,
        image_data: &ImageData,
    ) -> Result<crate::gpu::texture_pool::PooledTexture> {
        image_data.as_gpu_texture(&mut self.texture_context())
    }

    /// Resize an image to the target size, using `Fit` placement (letterboxing) and linear filtering.
    pub fn resize_image(
        &mut self,
        image_data: &ImageData,
        target_size: ImageSize,
        behaviour: runtime_desc::prelude::ResizeBehaviour,
    ) -> Result<ImageData> {
        image_data.resized(target_size, behaviour, &mut self.texture_context())
    }

    /// Submit a non-blocking GPU readback for the given ImageData.
    /// Returns a `PendingReadback` that can be waited on later.
    pub fn submit_image_readback(
        &mut self,
        image_data: &ImageData,
    ) -> Result<crate::image_data::PendingReadback> {
        image_data.submit_readback(&mut self.texture_context())
    }

    /// Get or create a cached `TextureBlitter` for the given destination
    /// `format` and sampling `filter`. Compiling the blit shader and creating
    /// a render pipeline is expensive, so callers should always go through this
    /// accessor instead of constructing a `TextureBlitter` directly.
    pub fn get_or_create_blitter(
        &mut self,
        format: wgpu::TextureFormat,
        filter: wgpu::FilterMode,
    ) -> Arc<TextureBlitter> {
        self.blitter_cache
            .get_or_create(&self.wgpu.device, format, filter)
    }

    #[instrument]
    pub fn set_runtime_graph(&mut self, desc: &RuntimeGraphDesc) -> Result<()> {
        let mut graph = RuntimeGraph::new(&self.wgpu, desc)?;
        graph.preload(&mut self.image_library);
        self.graph = graph;
        self.texture_pool.clear(); // Make sure we dont't keep too many textures alive if the new runtime graph requires less/different textures than the old one. It's okay to recreate some textures during runtime graph creation time, since it should't happen live during a show anyways.

        // Lazy audio activation: open the mic only if the graph needs it.
        // Preallocate the buffer using the actual device sample rate so the first frame has data.
        if let Some(duration) = max_audio_input_duration(desc) {
            self.audio_duration = Some(duration);
            if self.audio_capture.is_none() {
                match AudioCapture::new_default_device(duration) {
                    Ok(capture) => self.audio_capture = Some(capture),
                    Err(err) => debug!("Failed to open audio capture device: {err}"), // TODO(Audio) should return an error to be logged to the user
                }
            } else if let Some(capture) = &self.audio_capture {
                capture.ensure_buffer_duration(duration);
            }
        } else {
            self.audio_capture = None;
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
        self.graph = RuntimeGraph::empty();
        Ok(())
    }

    /// Render the current graph and return the output image data.
    /// Does NOT present to a window or update time - the caller controls time explicitly  (e.g. by calling `update_variables()`).
    /// See `32-Device Loss Check in render().md`.
    pub fn render(
        &mut self,
        variables: &dyn VariableStore,
        render_size: ImageSize,
    ) -> Result<ImageData> {
        if let Some(error) = self.wgpu.take_device_lost_error() {
            self.recover_from_device_loss()?;
            return Err(error.into());
        }
        // Catch errors left over from a previous frame (e.g. async validation errors
        // produced after the previous render() returned).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return Err(error.into());
        }

        // Actual execution
        let output = self.execute_graph(variables, render_size)?;

        // Catch errors produced during this frame's execution (e.g. invalid pipeline in a draw call).
        if let Some(error) = self.wgpu.take_uncaptured_error() {
            return Err(error.into());
        }

        // Enforce the invariant that the graph always outputs an image at the
        // requested render_size. Data-source nodes (LoadImage, VideoPlayer) and ISF
        // passes with a custom WIDTH/HEIGHT produce images at their own size; we fit
        // them into render_size here, in one place, instead of injecting a resize node
        // into the graph. `resized()` is a no-op clone when sizes already match.
        // See `81-Render Size at the Output Boundary.md`.
        let fit_to_render_size = ResizeBehaviour {
            placement: ResizePlacement::Fit,
            filter: ResizeFilter::Linear,
        };
        match output {
            Some(RuntimeData::Image(image_data)) => {
                image_data.resized(render_size, fit_to_render_size, &mut self.texture_context())
            }
            Some(_) => Err("Output node should produce an Image".into()),
            // HACK: a graph with no output node has no image to size, so we stretch a
            // transparent 1x1 up to render_size just to return the requested dimensions.
            // The no-output-image case needs a proper design at some point.
            None => self.image_library.get_flat_color(0., 0., 0., 0.).resized(
                render_size,
                fit_to_render_size,
                &mut self.texture_context(),
            ),
        }
    }

    /// Convert an ImageData to an RGBA8 image, using this runtime's GPU resources.
    /// Downloads from GPU if the ImageData only has a GPU texture.
    pub fn to_cpu_image_rgba8(&mut self, image_data: &ImageData) -> Result<image::RgbaImage> {
        image_data.to_cpu_image_rgba8(&mut self.texture_context())
    }

    /// Execute all nodes in the graph without presenting or updating time.
    /// Returns the output node's data if the graph has an output node, or None for side-effect-only graphs.
    fn execute_graph(
        &mut self,
        variables: &dyn VariableStore,
        render_size: ImageSize,
    ) -> Result<Option<RuntimeData>> {
        // Check for audio device changes before executing
        if let Some(capture) = &mut self.audio_capture {
            capture.maybe_reconnect();
        }

        let mut encoder: Option<wgpu::CommandEncoder> = None;
        let mut shared = SharedContext {
            wgpu: &self.wgpu,
            variables,
            render_size,
            encoder: &mut encoder,
            texture_pool: &mut self.texture_pool,
            image_library: &mut self.image_library,
            mipmap_generator: &mut self.mipmap_generator,
            sampler_cache: &mut self.sampler_cache,
            blitter_cache: &mut self.blitter_cache,
            audio_capture: self.audio_capture.as_ref(),
            input_pins: &[],
        };

        self.graph.execute(&mut shared)?;

        // Flush any remaining GPU work
        if let Some(enc) = encoder {
            self.wgpu.queue.submit([enc.finish()]);
        }

        self.image_library.maybe_cleanup();

        Ok(self.graph.output_data())
    }

    /// Update all system variables (time, frame_index, date) for the current frame.
    /// Called once per frame, before rendering.
    /// See `65-Time and FrameIndex Variable Types.md`.
    pub fn update_variables(&mut self, variables: &mut dyn VariableStore) {
        let real_delta_time = self.compute_real_delta_time();
        Self::update_time(variables, real_delta_time);
        Self::update_frame_index(variables);
        Self::update_date(variables);
        self.graph.on_before_frame(variables);
        // TODO(Runtime) Event
    }

    /// Compute real elapsed time since last call as nanoseconds. Returns 0 on the first call.
    fn compute_real_delta_time(&mut self) -> i64 {
        let now = std::time::Instant::now();
        let delta_nanos = match self.last_update_instant {
            Some(prev) => (now - prev).as_nanos() as i64,
            None => 0,
        };
        self.last_update_instant = Some(now);
        delta_nanos
    }

    #[instrument(skip(variables))]
    fn update_time(variables: &mut dyn VariableStore, real_delta_time_in_nanoseconds: i64) {
        let global_time_speed =
            match variables.get(VariableIdRef::new("/Exposed/global_time_speed")) {
                Some(NamedVariable {
                    variable: Variable::Float(data, _),
                    ..
                }) => data.0,
                _ => {
                    debug_assert!(
                        false,
                        "global_time_speed system variable missing or wrong type - should be added by add_system_variables"
                    );
                    1.0
                }
            };

        variables.for_each_mut(&mut |_, named_variable| {
            if let Variable::Time(data, metadata) = &mut named_variable.variable {
                // Skip the first increment so the first frame sees time=0 (ISF spec).
                // Also reset by Switcher on scene change.
                if !data.has_been_updated {
                    data.has_been_updated = true;
                    return;
                }
                if metadata.is_paused {
                    // set_time with same value produces delta_time=0
                    let t = data.time_in_nanoseconds_i64();
                    data.set_time_in_nanoseconds_i64(t);
                    return;
                }
                let speed = (metadata.speed * global_time_speed) as f64;
                let delta_nanos = match metadata.timestep {
                    TimestepMode::Realtime => real_delta_time_in_nanoseconds,
                    TimestepMode::Fixed {
                        nanoseconds_per_step,
                    } => nanoseconds_per_step,
                };
                let scaled_delta_nanos = (delta_nanos as f64 * speed) as i64;
                data.set_time_in_nanoseconds_i64(
                    data.time_in_nanoseconds_i64() + scaled_delta_nanos,
                );
            }
        });
    }

    fn update_frame_index(variables: &mut dyn VariableStore) {
        variables.for_each_mut(&mut |_, named_variable| {
            if let Variable::FrameIndex(data, metadata) = &mut named_variable.variable {
                if !data.has_been_updated {
                    data.has_been_updated = true;
                    return;
                }
                if !metadata.is_paused {
                    data.increment();
                }
            }
        });
    }

    /// Update all Date variables that have `auto_update` enabled, from the real wall clock.
    /// Called before each render so shaders always see the current date/time,
    /// regardless of whether simulation time is paused.
    fn update_date(variables: &mut dyn VariableStore) {
        let now = chrono::Local::now();
        let seconds_in_day = chrono::Timelike::num_seconds_from_midnight(&now) as f32
            + chrono::Timelike::nanosecond(&now) as f32 / 1_000_000_000.0;
        let year = chrono::Datelike::year(&now) as f32;
        let month = chrono::Datelike::month(&now) as f32;
        let day = chrono::Datelike::day(&now) as f32;

        variables.for_each_mut(&mut |_, named_variable| {
            if let Variable::Date(data, metadata) = &mut named_variable.variable
                && metadata.auto_update
            {
                data.0.x = year;
                data.0.y = month;
                data.0.z = day;
                data.0.w = seconds_in_day;
            }
        });
    }
}

fn max_audio_input_duration(desc: &RuntimeGraphDesc) -> Option<Duration> {
    desc.nodes
        .iter()
        .filter_map(|node| {
            let from_subgraphs = node
                .subgraphs()
                .iter()
                .filter_map(max_audio_input_duration)
                .max();
            let from_self = match node {
                RuntimeNodeDesc::AudioInput(audio) => Some(audio.input_duration),
                _ => None,
            };
            from_self.max(from_subgraphs)
        })
        .max()
}
