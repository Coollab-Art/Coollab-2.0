use crate::prelude::*;
// use crate::render_targets_library::RenderTargetsLibrary;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::sync::Arc;
use std::sync::Mutex;
use wgpu::{ExperimentalFeatures, MemoryHints, Trace};

/// Owns the wgpu adapter, device, queue, and (optionally) a surface. Created
/// once per `Runtime` and threaded through every GPU node. Sets up custom
/// error handlers so device-loss and uncaptured wgpu errors surface as
/// `Result`s instead of panicking — see `Post-Mortems/27-Wgpu Error
/// Handling.md` and `Post-Mortems/32-Device Loss Check in render().md`.
// TODO(GPU) splitting WgpuContext into a base GPU context (adapter/device/queue) and a windowed context (surface) would be cleaner, especially for the headless mode
#[derive(Debug)]
pub struct WgpuContext {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface: Option<wgpu::Surface<'static>>, // TODO(GPU) do we really store the surface? Also this forces the WgpuContext and all its parents to have a lifetime
    pub surface_config: Option<wgpu::SurfaceConfiguration>,
    /// Stores the device lost error message, if the device has been lost.
    /// Checked and cleared by `take_device_lost_error()`.
    device_lost_message: Arc<Mutex<Option<String>>>,
    /// Stores the most recent uncaptured wgpu error, if any.
    /// Checked and cleared by `take_uncaptured_error()`.
    uncaptured_error: Arc<Mutex<Option<String>>>,
    // pub render_targets_library: RenderTargetsLibrary,
}

fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'_> {
    wgpu::DeviceDescriptor {
        label: Some("Device"),
        experimental_features: ExperimentalFeatures::disabled(),
        memory_hints: MemoryHints::Performance,
        required_features: wgpu::Features::FLOAT32_FILTERABLE, /* ISF buffers might want Rgba32f */
        required_limits: adapter.limits(),
        trace: Trace::Off,
    }
}

/// Set up error handlers on a newly created device.
/// See `27-Wgpu Error Handling.md`
fn setup_device_error_handlers(
    device: &wgpu::Device,
    device_lost_message: &Arc<Mutex<Option<String>>>,
    uncaptured_error: &Arc<Mutex<Option<String>>>,
) {
    // Replace wgpu's default uncaptured error handler (which panics) with one
    // that stores the error so it can be surfaced as a Result by the runtime.
    let uncaptured_error_clone = uncaptured_error.clone();
    device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
        if let Ok(mut slot) = uncaptured_error_clone.lock() {
            *slot = Some(format!("wgpu uncaptured error: {error}"));
        }
    }));

    // Store device loss error so the runtime can surface it as a Result and attempt recovery
    let device_lost_message_clone = device_lost_message.clone();
    device.set_device_lost_callback(move |reason, message| {
        if let Ok(mut slot) = device_lost_message_clone.lock() {
            *slot = Some(format!("GPU device lost ({reason:?}): {message}"));
        }
    });
}

impl WgpuContext {
    pub async fn new<W>(window: W, window_size: ImageSize) -> Self
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window).unwrap();
        let mut context = Self::create(&instance, Some(&surface)).await;

        let surface_capabilities = surface.get_capabilities(&context.adapter);
        let surface_config = configure_default_surface(
            &surface,
            &context.device,
            &surface_capabilities,
            window_size,
        );
        context.surface = Some(surface);
        context.surface_config = Some(surface_config);
        context
    }

    /// Create a headless GPU context without a window surface.
    /// Used for offline rendering (e.g. snapshot tests, image export).
    pub async fn new_headless() -> Self {
        let instance = wgpu::Instance::default();
        Self::create(&instance, None).await
    }

    /// Create a WgpuContext that shares an existing device/queue/adapter.
    /// Used to share GPU resources with an external renderer (e.g. Blitz/Vello).
    pub fn new_from_existing(
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Self {
        let device_lost_message = Arc::new(Mutex::new(None));
        let uncaptured_error = Arc::new(Mutex::new(None));
        setup_device_error_handlers(&device, &device_lost_message, &uncaptured_error);

        WgpuContext {
            adapter,
            device,
            queue,
            surface: None,
            surface_config: None,
            device_lost_message,
            uncaptured_error,
        }
    }

    /// Request an adapter + device, set up error handlers, and return a base context
    /// (without surface). The `compatible_surface` hint guides adapter selection.
    async fn create(
        instance: &wgpu::Instance,
        compatible_surface: Option<&wgpu::Surface<'_>>,
    ) -> Self {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface,
            })
            .await
            .unwrap();
        let (device, queue) = adapter
            .request_device(&device_descriptor(&adapter))
            .await
            .unwrap();

        let device_lost_message = Arc::new(Mutex::new(None));
        let uncaptured_error = Arc::new(Mutex::new(None));
        setup_device_error_handlers(&device, &device_lost_message, &uncaptured_error);

        WgpuContext {
            adapter,
            device,
            queue,
            surface: None,
            surface_config: None,
            device_lost_message,
            uncaptured_error,
        }
    }

    /// Recreate the GPU device after device loss.
    /// The adapter and surface survive device loss; only device + queue need replacement.
    pub fn recreate_device(&mut self) -> Result<()> {
        let (device, queue) = pollster::block_on(
            self.adapter
                .request_device(&device_descriptor(&self.adapter)),
        )
        .map_err(|e| format!("Failed to recreate GPU device: {e}"))?;

        setup_device_error_handlers(&device, &self.device_lost_message, &self.uncaptured_error);
        if let Ok(mut slot) = self.device_lost_message.lock() {
            *slot = None;
        }
        if let (Some(surface), Some(surface_config)) = (&self.surface, &self.surface_config) {
            surface.configure(&device, surface_config);
        }
        self.device = device;
        self.queue = queue;
        Ok(())
    }

    /// Returns and clears the device lost error message, if the device has been lost.
    pub fn take_device_lost_error(&self) -> Option<String> {
        self.device_lost_message.lock().ok()?.take()
    }

    /// Returns and clears the most recent uncaptured wgpu error, if any.
    pub fn take_uncaptured_error(&self) -> Option<String> {
        self.uncaptured_error.lock().ok()?.take()
    }

    pub fn resize(&mut self, size: ImageSize) {
        let Some(surface_config) = &mut self.surface_config else {
            return;
        };
        surface_config.width = size.width.max(1); // TODO(GPU) the max(1) shouldn't be needed since ImageSize should already guarantee that
        surface_config.height = size.height.max(1);
        if let Some(surface) = &self.surface {
            surface.configure(&self.device, surface_config);
        }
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

/// Configure `surface` with `RENDER_ATTACHMENT` usage, the preferred non-sRGB
/// format, and FIFO present mode. Returns the resulting `SurfaceConfiguration`
/// so callers can keep it around for resize.
pub fn configure_default_surface(
    surface: &wgpu::Surface<'_>,
    device: &wgpu::Device,
    capabilities: &wgpu::SurfaceCapabilities,
    size: ImageSize,
) -> wgpu::SurfaceConfiguration {
    let config = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format: prefer_non_srgb_surface_format(&capabilities.formats),
        width: size.width.max(1),
        height: size.height.max(1),
        present_mode: wgpu::PresentMode::Fifo,
        alpha_mode: capabilities.alpha_modes[0],
        view_formats: vec![],
        desired_maximum_frame_latency: 2,
    };
    surface.configure(device, &config);
    config
}
