use crate::prelude::*;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::sync::Arc;
use std::sync::Mutex;
use utils::lock;
use wgpu::{ExperimentalFeatures, MemoryHints, Trace};

/// Attached to the error of a GPU call that ran out of memory, for the
/// cache store to drop what it can and try again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfGpuMemory;

/// Attached to the error of what the GPU cannot run, lacking a feature or a
/// limit it needs, which no build of ours gives it. The error's headline
/// names what is missing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuFeatureMissing;

/// A number that moves each time the device is recreated, so a simulation
/// built for the old one is refused rather than run against the new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceGeneration(u64);

/// The device, its queue and the adapter it came from: what creating a GPU
/// object needs. Clonable to any thread - a `RuntimeHandle` carries one, so a
/// simulation is instantiated on a worker - and stamped with which creation
/// of the device it is. Owns `submit()`, the one place a command encoder is
/// submitted and its deferred errors captured - see `27-Wgpu Error Handling.md`,
/// `150-Encoder Submit Error Scope.md` and `32-Device Loss Check in render().md`.
#[derive(Debug, Clone)]
pub struct GpuDevice {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub generation: DeviceGeneration,
}

impl GpuDevice {
    /// Waits until the GPU has run everything submitted. Blocks; never in a
    /// frame of an app. Native only: a browser cannot wait on the GPU.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_until_idle(&self) -> Result<()> {
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map(|_| ())
            .context("waiting for the GPU")
    }

    /// Turns the async wgpu errors `callback` provokes into an `Err`, phrased as
    /// "GPU failed to {what_failed}". wgpu reports most GPU failures out-of-band
    /// rather than returning them, so any call that can fail asynchronously
    /// (resource creation, command submission) belongs inside one of these.
    /// The error scopes are per thread, so a worker's errors are its own.
    /// See `27-Wgpu Error Handling.md`.
    pub fn catch_errors<T>(&self, what_failed: &str, callback: impl FnOnce() -> T) -> Result<T> {
        // A scope captures only its own kind of error and lets the others through to
        // the uncaptured handler, so being exhaustive means one scope per kind. They
        // are thread-local and must be popped in reverse order, hence pushing and
        // popping in this one function; the pops resolve without polling the device.
        let error_scopes = [
            wgpu::ErrorFilter::OutOfMemory,
            wgpu::ErrorFilter::Validation,
            wgpu::ErrorFilter::Internal,
        ]
        .map(|filter| self.device.push_error_scope(filter));

        let value = callback();

        // Pop every scope even once one has reported, otherwise the stack is unbalanced
        // and the next `pop` panics.
        let mut first_error = None;
        // TODO(Web) a browser can't block on the pops, which resolve as promises:
        // the error would have to be reported a frame late. See
        // `150-Encoder Submit Error Scope.md`.
        #[cfg_attr(
            target_arch = "wasm32",
            expect(
                clippy::disallowed_methods,
                reason = "TODO(Web): see the comment above"
            )
        )]
        for error_scope in error_scopes.into_iter().rev() {
            if let Some(error) = pollster::block_on(error_scope.pop()) {
                first_error = first_error.or(Some(error));
            }
        }
        match first_error {
            // Running out of memory is the user's scene being too big for
            // the GPU; anything else is a call of ours the GPU refused.
            Some(error) => {
                let out_of_memory = matches!(error, wgpu::Error::OutOfMemory { .. });
                let context = format!("the GPU failed to {what_failed}");
                Err(if out_of_memory {
                    Error::from(error)
                        .context(context)
                        .fix("lower the render size, or close other apps that use the GPU")
                        .attach(OutOfGpuMemory)
                } else {
                    Error::from(error).internal_context(context)
                })
            }
            None => Ok(value),
        }
    }

    /// The only place render-pass validation errors can be caught: wgpu defers them
    /// (draw calls, bind-group compatibility, vertex-buffer limits) to `finish()`, so
    /// a scope around the render pass itself catches nothing. Always flush through
    /// here rather than `queue.submit([encoder.finish()])`.
    /// See `150-Encoder Submit Error Scope.md`.
    pub fn submit(&self, encoder: wgpu::CommandEncoder) -> Result<()> {
        self.catch_errors("record commands", || self.queue.submit([encoder.finish()]))?;
        Ok(())
    }
}

/// The [`GpuDevice`] and (optionally) a surface. Created once per
/// `Runtime`, with error handlers that turn a device loss and an uncaptured
/// wgpu error into `Result`s instead of panics - see
/// `27-Wgpu Error Handling.md` and `32-Device Loss Check in render().md`.
// TODO(GPU) the surface half wants a type of its own (does the context need to store the surface at all?), so a headless context holds no `Option<Surface>` and `WindowOutput::new` takes the windowed one - which makes its missing-surface error impossible
#[derive(Debug)]
pub struct WgpuContext {
    pub gpu: GpuDevice,
    pub surface: Option<wgpu::Surface<'static>>,
    pub surface_config: Option<wgpu::SurfaceConfiguration>,
    /// Why the device was lost, until `recreate_device` replaces it.
    device_lost_message: Arc<Mutex<Option<Error>>>,
    /// Checked and cleared by `take_uncaptured_error()`.
    uncaptured_error: Arc<Mutex<Option<Error>>>,
}

/// A wgpu instance taking wgpu's environment variables into account: `WGPU_BACKEND=vulkan`
/// picks a backend (with `VK_DRIVER_FILES` naming lavapipe's ICD, CI's software GPU),
/// `WGPU_VALIDATION` and the other `WGPU_*` flags turn on wgpu's debugging.
pub fn new_instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env())
}

fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'_> {
    wgpu::DeviceDescriptor {
        label: Some("Device"),
        experimental_features: ExperimentalFeatures::disabled(),
        memory_hints: MemoryHints::Performance,
        required_features: wgpu::Features::FLOAT32_FILTERABLE // ISF buffers might want Rgba32f
            | wgpu::Features::POLYGON_MODE_LINE // TODO(3D) remove (used for 3D tests using wireframe renderer)
            // Pass timestamps, for the op profiler, an indirect draw from
            // another instance than the first, and subgroup operations, which
            // the GPU sort ranks its keys with (`sorted_by_keys`),
            // where the adapter has them.
            | (adapter.features()
                & (wgpu::Features::TIMESTAMP_QUERY
                    | wgpu::Features::INDIRECT_FIRST_INSTANCE
                    | wgpu::Features::SUBGROUP)),
        required_limits: adapter.limits(),
        trace: Trace::Off,
    }
}

/// An adapter, and a device with everything the Runtime needs - for its own
/// `WgpuContext`, or for an app that creates the device itself and hands it
/// to `Runtime::new_from_existing`. `compatible_surface` guides the choice of
/// adapter.
pub async fn request_gpu(
    instance: &wgpu::Instance,
    compatible_surface: Option<&wgpu::Surface<'_>>,
) -> Result<(wgpu::Adapter, wgpu::Device, wgpu::Queue)> {
    #[cfg(not(target_arch = "wasm32"))]
    let named = adapter_named_by_env(instance, compatible_surface).await?;
    #[cfg(target_arch = "wasm32")]
    let named = None;
    let adapter = match named {
        Some(adapter) => adapter,
        None => request_adapter(instance, compatible_surface).await?,
    };
    let (device, queue) = adapter
        .request_device(&device_descriptor(&adapter))
        .await
        .context("could not open the GPU")
        .fix("update your graphics drivers")?;
    Ok((adapter, device, queue))
}

/// The adapter whose name contains `WGPU_ADAPTER_NAME`, as wgpu's examples read it, when it is
/// set: `WGPU_ADAPTER_NAME="basic render"` runs on Windows' software DX12 adapter (WARP), as a
/// machine with no GPU does.
#[cfg(not(target_arch = "wasm32"))]
async fn adapter_named_by_env(
    instance: &wgpu::Instance,
    compatible_surface: Option<&wgpu::Surface<'_>>,
) -> Result<Option<wgpu::Adapter>> {
    let Ok(name) = std::env::var("WGPU_ADAPTER_NAME") else {
        return Ok(None);
    };
    let name = name.to_lowercase();
    let adapters = instance.enumerate_adapters(wgpu::Backends::all()).await;
    let named = adapters.into_iter().find(|adapter| {
        adapter.get_info().name.to_lowercase().contains(&name)
            && compatible_surface.is_none_or(|surface| adapter.is_surface_supported(surface))
    });
    named
        .with_context(|| format!("no GPU named like '{name}' (WGPU_ADAPTER_NAME)"))
        .fix("unset WGPU_ADAPTER_NAME, or set it to a part of an adapter's name")
        .map(Some)
}

async fn request_adapter(
    instance: &wgpu::Instance,
    compatible_surface: Option<&wgpu::Surface<'_>>,
) -> Result<wgpu::Adapter> {
    instance
        .request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface,
            // Bucketing exists to stop untrusted content fingerprinting the
            // GPU via its exact limits. We are a desktop app, so report the
            // real limits.
            apply_limit_buckets: false,
        })
        .await
        .context("no usable GPU was found")
        .fix("update your graphics drivers")
}

/// See `27-Wgpu Error Handling.md`.
fn setup_device_error_handlers(
    device: &wgpu::Device,
    device_lost_message: &Arc<Mutex<Option<Error>>>,
    uncaptured_error: &Arc<Mutex<Option<Error>>>,
) {
    // Replace wgpu's default uncaptured error handler (which panics) with one
    // that stores the error so it can be surfaced as a Result by the runtime.
    let uncaptured_error_clone = uncaptured_error.clone();
    // An error outside an error scope is a call of ours the GPU refused.
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
        *lock(&uncaptured_error_clone) = Some(
            Error::from(error).internal_context("the GPU refused a call outside any error scope"),
        );
    }));

    // Store device loss error so the runtime can surface it as a Result and attempt recovery
    let device_lost_message_clone = device_lost_message.clone();
    device.set_device_lost_callback(move |reason, message| {
        *lock(&device_lost_message_clone) = Some(
            user_error!("the GPU was lost ({reason:?}): {message}")
                .fix("update your graphics drivers if this keeps happening"),
        );
    });
}

impl WgpuContext {
    pub async fn new<W>(window: W, window_size: ImageSize) -> Result<Self>
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let instance = new_instance();
        let surface = instance
            .create_surface(window)
            .context("creating the window's surface")?;
        let mut context = Self::create(&instance, Some(&surface)).await?;

        let surface_capabilities = surface.get_capabilities(&context.gpu.adapter);
        let surface_config = configure_default_surface(
            &surface,
            &context.gpu.device,
            &surface_capabilities,
            window_size,
        )?;
        context.surface = Some(surface);
        context.surface_config = Some(surface_config);
        Ok(context)
    }

    /// For offline rendering (e.g. snapshot tests, image export).
    pub async fn new_headless() -> Result<Self> {
        let instance = new_instance();
        Self::create(&instance, None).await
    }

    /// Adopts a device the host created, for sharing GPU resources with it. The
    /// device must come from `request_gpu`, which asks for the features we need.
    /// Replaces the host's uncaptured-error and device-lost callbacks.
    pub fn new_from_existing(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Self {
        let device_lost_message = Arc::new(Mutex::new(None));
        let uncaptured_error = Arc::new(Mutex::new(None));
        setup_device_error_handlers(&device, &device_lost_message, &uncaptured_error);

        WgpuContext {
            gpu: GpuDevice {
                adapter,
                device,
                queue,
                generation: DeviceGeneration(0),
            },
            surface: None,
            surface_config: None,
            device_lost_message,
            uncaptured_error,
        }
    }

    /// The `compatible_surface` hint guides adapter selection.
    async fn create(
        instance: &wgpu::Instance,
        compatible_surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Self> {
        let (adapter, device, queue) = request_gpu(instance, compatible_surface).await?;
        Ok(Self::new_from_existing(adapter, device, queue))
    }

    /// A new device and queue from the same adapter, the surface kept; the
    /// generation moves so that what was built for the lost device is
    /// refused.
    // TODO(GPU) The adapter does not always survive: on a device lost to a GPU timeout, requesting one from it failed with "Parent device is lost" (the tests bench, sponza). The loss stays until a retry succeeds; if retrying never does, request a new adapter from the instance, as WebGPU requires anyway - which the editor cannot, its device being egui-wgpu's.
    pub fn recreate_device(&mut self) -> Result<()> {
        #[cfg_attr(
            target_arch = "wasm32",
            expect(
                clippy::disallowed_methods,
                reason = "TODO(Web): a browser cannot block on the device request"
            )
        )]
        let (device, queue) = pollster::block_on(
            self.gpu
                .adapter
                .request_device(&device_descriptor(&self.gpu.adapter)),
        )
        .context("recreating the GPU device")?;

        setup_device_error_handlers(&device, &self.device_lost_message, &self.uncaptured_error);
        *lock(&self.device_lost_message) = None;
        if let (Some(surface), Some(surface_config)) = (&self.surface, &self.surface_config) {
            surface.configure(&device, surface_config);
        }
        self.gpu = GpuDevice {
            adapter: self.gpu.adapter.clone(),
            device,
            queue,
            generation: DeviceGeneration(self.gpu.generation.0 + 1),
        };
        Ok(())
    }

    /// Why the device was lost, while it is: a recovery that failed leaves
    /// it lost, for the next pull to try again.
    pub fn device_lost_error(&self) -> Option<Error> {
        lock(&self.device_lost_message).clone()
    }

    pub fn take_uncaptured_error(&self) -> Option<Error> {
        lock(&self.uncaptured_error).take()
    }

    pub fn resize(&mut self, size: ImageSize) {
        let Some(surface_config) = &mut self.surface_config else {
            return;
        };
        surface_config.width = size.width();
        surface_config.height = size.height();
        if let Some(surface) = &self.surface {
            surface.configure(&self.gpu.device, surface_config);
        }
    }
}

/// Picks a non-sRGB surface format so that the shaders' sRGB output passes through
/// unchanged. Falls back to the first available format if they are all sRGB, and
/// errs when there is none: a surface the adapter cannot present to.
/// See `59-Surface Color Space Handling.md`.
pub fn prefer_non_srgb_surface_format(
    formats: &[wgpu::TextureFormat],
) -> Result<wgpu::TextureFormat> {
    formats
        .iter()
        .find(|format| !format.is_srgb())
        .or_else(|| formats.first())
        .copied()
        .internal_context("the surface supports no format on this GPU")
}

/// Returns the resulting `SurfaceConfiguration` so callers can keep it around for resize.
pub fn configure_default_surface(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    capabilities: &wgpu::SurfaceCapabilities,
    size: ImageSize,
) -> Result<wgpu::SurfaceConfiguration> {
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format: prefer_non_srgb_surface_format(&capabilities.formats)?,
        width: size.width(),
        height: size.height(),
        present_mode: wgpu::PresentMode::Fifo,
        // `Auto` is supported for every format in `capabilities.formats` and
        // keeps the pre-30 behaviour; HDR output would pick a space here.
        color_space: wgpu::SurfaceColorSpace::Auto,
        alpha_mode: capabilities
            .alpha_modes
            .first()
            .copied()
            .internal_context("the surface supports no alpha mode on this GPU")?,
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
    };
    surface.configure(device, &config);
    Ok(config)
}
