use iced::widget::shader;
use iced::{Rectangle, mouse};
use runtime::Runtime;
use runtime::gpu::texture_blitter::TextureBlitter;
use std::sync::{Arc, Mutex};
use utils::ImageSize;

/// The shader Program that iced calls each frame.
pub struct Preview;

impl shader::Program<crate::Message> for Preview {
    type State = ();
    type Primitive = PreviewPrimitive;

    fn draw(
        &self,
        _state: &Self::State,
        _cursor: mouse::Cursor,
        bounds: Rectangle,
    ) -> Self::Primitive {
        PreviewPrimitive {
            width: bounds.width as u32,
            height: bounds.height as u32,
        }
    }
}

/// Lightweight value passed from `draw()` to `prepare()`/`render()` each frame.
#[derive(Debug)]
pub struct PreviewPrimitive {
    width: u32,
    height: u32,
}

impl iced::widget::shader::Primitive for PreviewPrimitive {
    type Pipeline = PreviewPipeline;

    fn prepare(
        &self,
        pipeline: &mut Self::Pipeline,
        _device: &wgpu::Device,
        _queue: &wgpu::Queue,
        _bounds: &Rectangle,
        _viewport: &iced::widget::shader::Viewport,
    ) {
        if self.width == 0 || self.height == 0 {
            pipeline.last_render = None;
            return;
        }

        let Some(runtime) = &pipeline.runtime else {
            return;
        };
        let mut runtime = runtime.lock().unwrap_or_else(|e| e.into_inner());
        runtime.update_date();

        let render_result = runtime.render(ImageSize {
            width: self.width,
            height: self.height,
        });

        match render_result {
            Ok(image_data) => {
                pipeline.last_render = image_data.first_gpu_texture_view();
            }
            Err(error) => {
                tracing::error!("Preview render failed: {error}");
                pipeline.last_render = None;
            }
        }

        runtime.advance_one_frame();
    }

    fn render(
        &self,
        pipeline: &Self::Pipeline,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        clip_bounds: &Rectangle<u32>,
    ) {
        let dst_rect = utils::Rect {
            x: clip_bounds.x as f32,
            y: clip_bounds.y as f32,
            w: clip_bounds.width as f32,
            h: clip_bounds.height as f32,
        };
        if let Some(src_view) = &pipeline.last_render {
            pipeline.blitter.blit(
                &pipeline.device,
                encoder,
                src_view,
                target,
                Some(dst_rect),
            );
        } else {
            // Clear to black within the widget bounds
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Preview clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            pass.set_viewport(
                dst_rect.x,
                dst_rect.y,
                dst_rect.w,
                dst_rect.h,
                0.0,
                1.0,
            );
            pass.set_scissor_rect(
                clip_bounds.x,
                clip_bounds.y,
                clip_bounds.width,
                clip_bounds.height,
            );
        }
    }
}

/// Long-lived GPU resources, created once by iced when the shader widget first appears.
pub struct PreviewPipeline {
    runtime: Option<Arc<Mutex<Runtime>>>,
    blitter: TextureBlitter,
    device: wgpu::Device,
    last_render: Option<wgpu::TextureView>,
}

impl iced::widget::shader::Pipeline for PreviewPipeline {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Self {
        let adapter = crate::ADAPTER.get().expect("Adapter not initialized");

        let mut runtime =
            Runtime::new_from_existing(adapter.clone(), device.clone(), queue.clone());
        crate::hot_reload::create_global_coollab_variables(&mut runtime);
        let runtime = Arc::new(Mutex::new(runtime));
        crate::RUNTIME.set(runtime.clone()).ok();

        let blitter = TextureBlitter::new(device, format);

        Self {
            runtime: Some(runtime),
            blitter,
            device: device.clone(),
            last_render: None,
        }
    }
}
