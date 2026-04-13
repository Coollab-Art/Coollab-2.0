// See `Output System Implementation.md`

use crate::gpu::texture_blitter::TextureBlitter;
use crate::image_data::ImageData;
use crate::runtime::Runtime;
use runtime_desc::output_configuration::SizeConstraint;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use utils::{ImageSize, Rect};
use variables::prelude::Blackboard;

/// Messages sent to the render thread.
pub enum RenderMessage {
    Resize(ImageSize),
    SetSizeConstraint(SizeConstraint),
    /// Attach to an output's rendered frame (stop rendering directly).
    AttachToOutput(Arc<Mutex<Option<ImageData>>>),
    /// Detach from output and resume rendering directly.
    Detach,
    Close,
}

/// Configuration for how the render loop behaves.
pub struct RenderLoopConfig {
    /// HACK: If true, this render loop calls `update_variables()` each frame to drive time.
    pub is_time_driver: bool,
    /// If set, stores each rendered frame here (for preview to read).
    pub last_frame: Option<Arc<Mutex<Option<ImageData>>>>,
    /// If set, called each frame to get the viewport size (width, height) in physical pixels.
    /// The render loop positions the viewport at the right edge of the surface.
    /// When None, the full surface is used.
    pub viewport_size_fn: Option<Box<dyn Fn() -> (f32, f32) + Send>>,
    /// If true, clears the entire surface to transparent before blitting.
    /// Needed for preview surfaces where the UI shows through transparent areas.
    pub clear_before_blit: bool,
}

/// Manages a render thread that renders to a wgpu surface.
/// Used for both output windows and preview surfaces.
/// App-agnostic: does not depend on any windowing system.
pub struct RenderLoop {
    sender: mpsc::Sender<RenderMessage>,
    last_frame: Option<Arc<Mutex<Option<ImageData>>>>,
}

impl RenderLoop {
    pub fn new(
        surface: wgpu::Surface<'static>,
        surface_config: wgpu::SurfaceConfiguration,
        blitter: TextureBlitter,
        runtime: Arc<Mutex<Runtime>>,
        blackboard: Arc<Mutex<Blackboard>>,
        config: RenderLoopConfig,
    ) -> Self {
        let last_frame = config.last_frame.clone();
        let (sender, receiver) = mpsc::channel();

        std::thread::spawn(move || {
            run(
                surface,
                surface_config,
                blitter,
                runtime,
                blackboard,
                receiver,
                config,
            );
        });

        Self { sender, last_frame }
    }

    pub fn send(&self, message: RenderMessage) {
        let _ = self.sender.send(message); // TODO don't ignore error
    }

    pub fn last_frame(&self) -> Option<&Arc<Mutex<Option<ImageData>>>> {
        self.last_frame.as_ref()
    }
}

/// Where the render loop gets its image from.
enum Source {
    /// Render directly via the runtime.
    Direct,
    /// Reuse another output's last rendered frame.
    Attached(Arc<Mutex<Option<ImageData>>>),
}

fn run(
    surface: wgpu::Surface<'static>,
    mut surface_config: wgpu::SurfaceConfiguration,
    blitter: TextureBlitter,
    runtime: Arc<Mutex<Runtime>>,
    blackboard: Arc<Mutex<Blackboard>>,
    receiver: mpsc::Receiver<RenderMessage>,
    config: RenderLoopConfig,
) {
    let mut source = Source::Direct;
    let mut size_constraint = SizeConstraint::None;

    loop {
        while let Ok(message) = receiver.try_recv() {
            match message {
                RenderMessage::Resize(size) => {
                    surface_config.width = size.width;
                    surface_config.height = size.height;
                    let rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
                    surface.configure(&rt.wgpu().device, &surface_config);
                }
                RenderMessage::SetSizeConstraint(constraint) => {
                    size_constraint = constraint;
                }
                RenderMessage::AttachToOutput(frame_slot) => {
                    source = Source::Attached(frame_slot);
                }
                RenderMessage::Detach => {
                    source = Source::Direct;
                }
                RenderMessage::Close => return,
            }
        }

        // Compute viewport and render size
        let (viewport, render_size) = match &config.viewport_size_fn {
            Some(size_fn) => {
                let (vw, vh) = size_fn();
                let window_width = surface_config.width as f32;
                let viewport = Rect {
                    x: window_width - vw,
                    y: 0.0,
                    w: vw.max(1.0),
                    h: vh.max(1.0),
                };
                let size = ImageSize {
                    width: (viewport.w as u32).max(1),
                    height: (viewport.h as u32).max(1),
                };
                (Some(viewport), size)
            }
            None => {
                let surface_size = ImageSize {
                    width: surface_config.width,
                    height: surface_config.height,
                };
                apply_size_constraint(&size_constraint, surface_size)
            }
        };

        // Get the image (and blit rect, which may differ from viewport when letterboxing)
        let (image_data, blit_rect) = match &source {
            Source::Direct => {
                // Lock ordering: Runtime first, then Blackboard. See `Editor architecture` in CLAUDE.md.
                let mut rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
                // Update all system variables (time, date) and snapshot Blackboard.
                // The lock is held only briefly for the update + clone.
                // See `Lock Contention and Image Preloading.md`.
                let bb_snapshot = if config.is_time_driver {
                    let mut bb = blackboard.lock().unwrap_or_else(|e| e.into_inner());
                    rt.update_variables(&mut *bb);
                    bb.clone()
                } else {
                    let bb = blackboard.lock().unwrap_or_else(|e| e.into_inner());
                    bb.clone()
                };
                match rt.render(&bb_snapshot, render_size) {
                    Ok(data) => {
                        // Store rendered frame for other consumers (e.g. preview)
                        if let Some(last_frame) = &config.last_frame
                            && let Ok(mut frame) = last_frame.lock()
                        {
                            *frame = Some(data.clone());
                        }
                        let rect = viewport.as_ref().map(|vp| letterbox_rect(&data, vp));
                        (data, rect)
                    }
                    Err(error) => {
                        tracing::error!("Render error: {error}");
                        continue;
                    }
                }
            }
            Source::Attached(frame_slot) => {
                let frame: std::sync::MutexGuard<'_, Option<ImageData>> =
                    frame_slot.lock().unwrap_or_else(|e| e.into_inner());
                match frame.clone() {
                    Some(data) => {
                        let rect = viewport.as_ref().map(|vp| letterbox_rect(&data, vp));
                        (data, rect)
                    }
                    None => continue,
                }
            }
        };

        // Get (or upload) the GPU texture for blitting to the surface.
        // CPU-only nodes like VideoPlayer need the upload path. See `Video Playback Node.md`.
        let src_texture = {
            let mut rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
            match rt.as_gpu_texture(&image_data) {
                Ok(texture) => texture,
                Err(error) => {
                    tracing::error!("Failed to get GPU texture: {error}");
                    continue;
                }
            }
        };
        let src_view = src_texture.create_view(&wgpu::TextureViewDescriptor::default());

        // get_current_texture() blocks on Fifo until vsync
        let surface_texture = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex)
            | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => tex,
            _ => continue,
        };
        let dst_view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let rt = runtime.lock().unwrap_or_else(|e| e.into_inner());

        let mut encoder =
            rt.wgpu()
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Render blit"),
                });

        // Clear when the UI shows through (preview) or when letterboxing leaves bars.
        let needs_clear = config.clear_before_blit || blit_rect.is_some();
        if needs_clear {
            encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &dst_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
        }

        blitter.blit(
            &rt.wgpu().device,
            &mut encoder,
            &src_view,
            &dst_view,
            blit_rect,
            true, // Shaders output sRGB
        );
        rt.wgpu().queue.submit([encoder.finish()]);
        drop(rt);

        surface_texture.present();
    }
}

/// Given a size constraint and the window's surface size, returns the render size
/// and an optional letterbox blit rect.
fn apply_size_constraint(
    constraint: &SizeConstraint,
    surface_size: ImageSize,
) -> (Option<Rect<f32>>, ImageSize) {
    match constraint {
        SizeConstraint::None => (None, surface_size),
        SizeConstraint::ForceSize(size) => {
            let render_size = ImageSize {
                width: size.width.max(1),
                height: size.height.max(1),
            };
            let blit_rect = letterbox_rect_from_size(render_size, surface_size);
            (Some(blit_rect), render_size)
        }
        SizeConstraint::ForceAspectRatio(ratio) => {
            let surface_aspect = surface_size.width as f32 / surface_size.height as f32;
            let render_size = if surface_aspect > *ratio {
                // Surface is wider than desired: fit height, shrink width
                ImageSize {
                    width: (surface_size.height as f32 * ratio).round() as u32,
                    height: surface_size.height,
                }
            } else {
                // Surface is taller than desired: fit width, shrink height
                ImageSize {
                    width: surface_size.width,
                    height: (surface_size.width as f32 / ratio).round() as u32,
                }
            };
            let render_size = ImageSize {
                width: render_size.width.max(1),
                height: render_size.height.max(1),
            };
            let blit_rect = letterbox_rect_from_size(render_size, surface_size);
            (Some(blit_rect), render_size)
        }
    }
}

/// Compute a centered rect inside `destination` that preserves `src_aspect`.
fn letterbox(src_aspect: f32, destination: &Rect<f32>) -> Rect<f32> {
    let dst_aspect = destination.w / destination.h;

    if src_aspect > dst_aspect {
        let fitted_height = destination.w / src_aspect;
        Rect {
            x: destination.x,
            y: destination.y + (destination.h - fitted_height) / 2.0,
            w: destination.w,
            h: fitted_height,
        }
    } else {
        let fitted_width = destination.h * src_aspect;
        Rect {
            x: destination.x + (destination.w - fitted_width) / 2.0,
            y: destination.y,
            w: fitted_width,
            h: destination.h,
        }
    }
}

fn letterbox_rect_from_size(image_size: ImageSize, surface_size: ImageSize) -> Rect<f32> {
    let destination = Rect {
        x: 0.0,
        y: 0.0,
        w: surface_size.width as f32,
        h: surface_size.height as f32,
    };
    letterbox(
        image_size.width as f32 / image_size.height as f32,
        &destination,
    )
}

/// Compute a centered rect inside `viewport` that preserves the image's aspect ratio.
pub fn letterbox_rect(image_data: &ImageData, viewport: &Rect<f32>) -> Rect<f32> {
    let image_size = match image_data.size() {
        Ok(size) => size,
        Err(_) => return viewport.clone(),
    };
    letterbox(image_size.width as f32 / image_size.height as f32, viewport)
}
