use crate::prelude::*;
// use crate::render_targets_library::RenderTargetsLibrary;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use wgpu::{ExperimentalFeatures, MemoryHints, Trace};

#[derive(Debug)]
pub struct WgpuContext {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface: wgpu::Surface<'static>, // TODO do we really store the surface? Also this forces the WgpuContext and all its parents to have a lifetime
    pub surface_config: wgpu::SurfaceConfiguration,
    pub device_is_lost: Arc<AtomicBool>,
    // pub render_targets_library: RenderTargetsLibrary,
}

fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor {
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
/// See docs/Dev/Design Decisions/2026-03-08 4-Wgpu Error Handling.md
fn setup_device_error_handlers(device: &wgpu::Device, device_is_lost: &Arc<AtomicBool>) {
    // Replace wgpu's default uncaptured error handler (which panics) with one that logs.
    // This is a safety net for any wgpu errors not explicitly wrapped in error scopes.
    device.on_uncaptured_error(Arc::new(|error: wgpu::Error| {
        tracing::error!("wgpu uncaptured error: {error}"); // TODO surface it in the next Runtime::update() as a Result, so users can see it
    }));

    // Track device loss so the runtime can stop sending GPU commands and attempt recovery
    let device_is_lost_for_callback = device_is_lost.clone();
    device.set_device_lost_callback(move |reason, message| {
        tracing::error!("GPU device lost ({reason:?}): {message}");
        device_is_lost_for_callback.store(true, Ordering::Release);
    });
}

impl WgpuContext {
    pub async fn new<W>(window: W, window_size: ImageSize) -> Self
    where
        W: HasWindowHandle + HasDisplayHandle + Send + Sync + 'static,
    {
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window).unwrap();

        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface), // Request an adapter which can render to our surface
            })
            .await
            .unwrap();

        let (device, queue) = adapter
            .request_device(&device_descriptor(&adapter))
            .await
            .unwrap();

        let device_is_lost = Arc::new(AtomicBool::new(false));
        setup_device_error_handlers(&device, &device_is_lost);

        let surface_capabilities = surface.get_capabilities(&adapter);
        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_capabilities.formats[0],
            width: window_size.width,
            height: window_size.height,
            present_mode: wgpu::PresentMode::Fifo,
            alpha_mode: surface_capabilities.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &surface_config);

        WgpuContext {
            adapter,
            device,
            queue,
            surface,
            surface_config,
            device_is_lost,
            // render_targets_library: Default::default(),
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

        setup_device_error_handlers(&device, &self.device_is_lost);
        self.device_is_lost.store(false, Ordering::Release);
        self.surface.configure(&device, &self.surface_config);
        self.device = device;
        self.queue = queue;
        Ok(())
    }

    pub fn resize(&mut self, size: ImageSize) {
        self.surface_config.width = size.width.max(1); // TODO the max(1) shouldn't be needed since ImageSize should already guarantee that
        self.surface_config.height = size.height.max(1);
        self.surface.configure(&self.device, &self.surface_config)
    }
}
