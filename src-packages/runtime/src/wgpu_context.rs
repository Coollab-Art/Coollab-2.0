use crate::prelude::*;
// use crate::render_targets_library::RenderTargetsLibrary;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use wgpu::{ExperimentalFeatures, MemoryHints, Trace};

#[derive(Debug)]
pub struct WgpuContext {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub surface: wgpu::Surface<'static>, // TODO do we really store the surface? Also this forces the WgpuContext and all its parents to have a lifetime
    pub surface_config: wgpu::SurfaceConfiguration,
    // pub render_targets_library: RenderTargetsLibrary,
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
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("Device"),
                experimental_features: ExperimentalFeatures::disabled(),
                memory_hints: MemoryHints::Performance,
                required_features: wgpu::Features::FLOAT32_FILTERABLE/* ISF buffers might want Rgba32f */,
                required_limits: adapter.limits(),
                trace: Trace::Off,
            })
            .await
            .unwrap();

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
            // render_targets_library: Default::default(),
        }
    }

    pub fn resize(&mut self, size: ImageSize) {
        self.surface_config.width = size.width.max(1); // TODO the max(1) shouldn't be needed since ImageSize should already guarantee that
        self.surface_config.height = size.height.max(1);
        self.surface.configure(&self.device, &self.surface_config)
    }
}
