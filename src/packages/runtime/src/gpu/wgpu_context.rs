use crate::prelude::*;
// use crate::render_targets_library::RenderTargetsLibrary;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::sync::Arc;
use std::sync::Mutex;
use utils::lock;
use wgpu::{ExperimentalFeatures, MemoryHints, Trace};

/// Attached to the error of a GPU call that ran out of memory, for the
/// cache store to drop what it can and try again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfGpuMemory;

/// The wgpu instance our GPUs come from: one whose allocations over the
/// budget the OS gives the process fail with an out-of-memory error, which
/// the cache store answers by dropping what it can, rather than losing the
/// device. DX12 and Vulkan only; elsewhere wgpu gives no such error.
pub fn new_instance() -> wgpu::Instance {
    wgpu::Instance::new(wgpu::InstanceDescriptor {
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds {
            for_resource_creation: Some(95),
            for_device_loss: None,
        },
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    })
}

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
    /// Turns the async wgpu errors `callback` provokes into an `Err`, phrased as
    /// "GPU failed to {what_failed}". wgpu reports most GPU failures out-of-band
    /// rather than returning them, so any call that can fail asynchronously
    /// (resource creation, command submission) belongs inside one of these.
    /// The error scopes are per thread, so a worker's errors are its own.
    /// See `27-Wgpu Error Handling.md`.
    pub fn catch_errors<T>(&self, what_failed: &str, callback: impl FnOnce() -> T) -> Result<T> {
        catch_device_errors(&self.device, what_failed, callback)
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

/// The [`GpuDevice`] with its error handlers and (optionally) a surface.
/// Created once per `Runtime`. Sets up custom error handlers so device-loss
/// and uncaptured wgpu errors surface as `Result`s instead of panicking -
/// see `27-Wgpu Error Handling.md` and `32-Device Loss Check in render().md`.
// TODO(GPU) the surface half wants a type of its own, so a headless context holds no `Option<Surface>` and `WindowOutput::new` takes the windowed one
#[derive(Debug)]
pub struct WgpuContext {
    pub gpu: GpuDevice,
    pub surface: Option<wgpu::Surface<'static>>, // TODO(GPU) do we really store the surface? Also this forces the WgpuContext and all its parents to have a lifetime
    pub surface_config: Option<wgpu::SurfaceConfiguration>,
    /// Checked and cleared by `take_device_lost_error()`.
    device_lost_message: Arc<Mutex<Option<Error>>>,
    /// Checked and cleared by `take_uncaptured_error()`.
    uncaptured_error: Arc<Mutex<Option<Error>>>,
    // pub render_targets_library: RenderTargetsLibrary,
}

fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'_> {
    wgpu::DeviceDescriptor {
        label: Some("Device"),
        experimental_features: ExperimentalFeatures::disabled(),
        memory_hints: MemoryHints::Performance,
        required_features: wgpu::Features::FLOAT32_FILTERABLE // ISF buffers might want Rgba32f
            | wgpu::Features::POLYGON_MODE_LINE, // TODO: remove (used for 3D tests using wireframe renderer)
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
    let adapter = instance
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
        .fix("update your graphics drivers")?;
    let (device, queue) = adapter
        .request_device(&device_descriptor(&adapter))
        .await
        .context("could not open the GPU")
        .fix("update your graphics drivers")?;
    Ok((adapter, device, queue))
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
        );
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

        let device_lost_message = Arc::new(Mutex::new(None));
        let uncaptured_error = Arc::new(Mutex::new(None));
        setup_device_error_handlers(&device, &device_lost_message, &uncaptured_error);

        Ok(WgpuContext {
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
        })
    }

    /// The adapter and surface survive device loss; only device + queue need
    /// replacement, and the generation moves so that what was built for the
    /// lost device is refused.
    pub fn recreate_device(&mut self) -> Result<()> {
        // TODO(Web) a browser can't block on the device request.
        #[allow(
            clippy::disallowed_methods,
            reason = "TODO(Web): a browser cannot block on the device request"
        )]
        let (device, queue) = pollster::block_on(
            self.gpu
                .adapter
                .request_device(&device_descriptor(&self.gpu.adapter)),
        )
        .context("Failed to recreate GPU device")?;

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

    pub fn take_device_lost_error(&self) -> Option<Error> {
        lock(&self.device_lost_message).take()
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

/// [`GpuDevice::catch_errors`].
fn catch_device_errors<T>(
    device: &wgpu::Device,
    what_failed: &str,
    callback: impl FnOnce() -> T,
) -> Result<T> {
    // A scope captures only its own kind of error and lets the others through to
    // the uncaptured handler, so being exhaustive means one scope per kind. They
    // are thread-local and must be popped in reverse order, hence pushing and
    // popping in this one function; the pops resolve without polling the device.
    let error_scopes = [
        wgpu::ErrorFilter::OutOfMemory,
        wgpu::ErrorFilter::Validation,
        wgpu::ErrorFilter::Internal,
    ]
    .map(|filter| device.push_error_scope(filter));

    let value = callback();

    // Pop every scope even once one has reported, otherwise the stack is unbalanced
    // and the next `pop` panics.
    let mut first_error = None;
    // TODO(Web) a browser can't block on the pops, which resolve as promises:
    // the error would have to be reported a frame late. See
    // `150-Encoder Submit Error Scope.md`.
    #[allow(
        clippy::disallowed_methods,
        reason = "TODO(Web): a browser cannot block on the error-scope pops"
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

/// Picks a non-sRGB surface format so that the shaders' sRGB output passes through
/// unchanged. Falls back to the first available format if they are all sRGB.
/// See `59-Surface Color Space Handling.md`.
pub fn prefer_non_srgb_surface_format(formats: &[wgpu::TextureFormat]) -> wgpu::TextureFormat {
    formats
        .iter()
        .find(|f| !f.is_srgb())
        .copied()
        .unwrap_or(formats[0]) // wgpu guarantees at least one format
}

/// Returns the resulting `SurfaceConfiguration` so callers can keep it around for resize.
pub fn configure_default_surface(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    capabilities: &wgpu::SurfaceCapabilities,
    size: ImageSize,
) -> wgpu::SurfaceConfiguration {
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format: prefer_non_srgb_surface_format(&capabilities.formats),
        width: size.width(),
        height: size.height(),
        present_mode: wgpu::PresentMode::Fifo,
        // `Auto` is supported for every format in `capabilities.formats` and
        // keeps the pre-30 behaviour; HDR output would pick a space here.
        color_space: wgpu::SurfaceColorSpace::Auto,
        alpha_mode: capabilities.alpha_modes[0],
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
    };
    surface.configure(device, &config);
    config
}
