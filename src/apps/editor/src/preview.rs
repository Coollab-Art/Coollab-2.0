// See `Embedded Preview.md`

use dioxus_native::prelude::*;
use dioxus_native::{CustomPaintCtx, CustomPaintSource, DeviceHandle, TextureHandle, use_wgpu};
use runtime::Runtime;
use runtime::gpu::texture_blitter::TextureBlitter;
use std::sync::{Arc, Mutex};
use utils::ImageSize;
use variables::prelude::Blackboard;

#[component]
pub fn Preview() -> Element {
    let paint_source_id = use_wgpu(|| PreviewPaintSource::new());
    rsx! {
        // display:grid makes the canvas fill the grid cell (inherits parent size)
        div { style: "display:grid; width:100%; height:100%;",
            canvas { "src": paint_source_id }
        }
    }
}

pub struct PreviewPaintSource {
    state: PreviewState,
}

enum PreviewState {
    Suspended,
    Active {
        runtime: Arc<Mutex<Runtime>>,
        device: wgpu::Device,
        queue: wgpu::Queue,
        /// Blits from the Runtime's output texture to our own Rgba8Unorm blit target.
        /// We need this indirection because Vello's `register_texture()` takes an owned
        /// `wgpu::Texture`, but the Runtime stores its output in `PooledTexture` (Arc-wrapped)
        /// which we can't give away. So we blit to a texture we own and register that instead.
        blitter: TextureBlitter,
        /// Double-buffering: Vello may still be reading `displayed_texture` on the GPU while
        /// we render the next frame. We render into `next_texture`, then swap the two.
        /// The old `displayed_texture` becomes the new `next_texture` for reuse next frame.
        displayed_texture: Option<TextureAndHandle>,
        next_texture: Option<TextureAndHandle>,
    },
}

struct TextureAndHandle {
    texture: wgpu::Texture,
    handle: TextureHandle,
}

impl PreviewPaintSource {
    pub fn new() -> Self {
        Self {
            state: PreviewState::Suspended,
        }
    }
}

impl CustomPaintSource for PreviewPaintSource {
    fn resume(&mut self, device_handle: &DeviceHandle) {
        let device = device_handle.device.clone();
        let queue = device_handle.queue.clone();
        let adapter = device_handle.adapter.clone();

        let runtime = Runtime::new_from_existing(adapter, device.clone(), queue.clone());
        let blackboard = Arc::new(Mutex::new(Blackboard::default()));
        crate::BLACKBOARD.set(blackboard.clone()).ok();
        let runtime = Arc::new(Mutex::new(runtime));
        crate::RUNTIME.set(runtime.clone()).ok();

        let blitter = TextureBlitter::new(&device, wgpu::TextureFormat::Rgba8Unorm);

        self.state = PreviewState::Active {
            runtime,
            device,
            queue,
            blitter,
            displayed_texture: None,
            next_texture: None,
        };
    }

    fn suspend(&mut self) {
        self.state = PreviewState::Suspended;
    }

    fn render(
        &mut self,
        mut ctx: CustomPaintCtx<'_>,
        width: u32,
        height: u32,
        _scale: f64,
    ) -> Option<TextureHandle> {
        if width == 0 || height == 0 {
            return None;
        }

        let PreviewState::Active {
            runtime,
            device,
            queue,
            blitter,
            displayed_texture,
            next_texture,
        } = &mut self.state
        else {
            return None;
        };

        // If next_texture size doesn't match, unregister and drop it
        if next_texture
            .as_ref()
            .is_some_and(|t| t.texture.width() != width || t.texture.height() != height)
        {
            let handle = next_texture.take().unwrap().handle;
            ctx.unregister_texture(handle);
        }

        // Create next_texture if needed
        let texture_and_handle = match next_texture {
            Some(existing) => existing,
            None => {
                let texture = create_blit_target(device, width, height);
                let handle = ctx.register_texture(texture.clone());
                next_texture.insert(TextureAndHandle { texture, handle })
            }
        };

        let next_handle = texture_and_handle.handle.clone();

        // Render the runtime graph
        // Lock blackboard first, then runtime, to maintain consistent lock ordering
        let Some(blackboard_arc) = crate::BLACKBOARD.get() else {
            return None;
        };
        let mut blackboard = blackboard_arc.lock().unwrap_or_else(|e| e.into_inner());
        let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());

        let dst_view = texture_and_handle
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Preview blit"),
        });

        // Try to render and blit; if no output, just clear the texture
        let render_result = runtime.render(&*blackboard, ImageSize { width, height });
        if let Err(error) = &render_result {
            tracing::error!("Preview render failed: {error}");
        }
        let has_output = render_result
            .ok()
            .and_then(|image_data| image_data.first_gpu_texture_view())
            .is_some_and(|src_view| {
                blitter.blit(device, &mut encoder, &src_view, &dst_view, None);
                true
            });

        if !has_output {
            // Clear to black so the canvas isn't invisible
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Preview clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
        }

        queue.submit([encoder.finish()]);

        runtime.update_variables(&mut *blackboard);
        drop(runtime);
        drop(blackboard);

        // Swap displayed and next
        std::mem::swap(next_texture, displayed_texture);

        Some(next_handle)
    }
}

fn create_blit_target(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("Preview blit target"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    })
}
