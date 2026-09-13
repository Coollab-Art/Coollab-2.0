// See `62-Output System.md`

use crate::executor::Runtime;
use crate::gpu::texture_blitter::{BlitSettings, TextureBlitter};
use crate::image_data::ImageData;
use crate::operations::prelude::ResizePlacement;
use crate::output_configuration::SizeConstraint;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use utils::{ImageSize, Rect};
use variables::prelude::Blackboard;

/// Control messages the main thread sends to a `RenderLoop`'s thread.
pub enum RenderMessage {
    Resize(ImageSize),
    SetSizeConstraint(SizeConstraint),
    /// Attach to an output's rendered frame (stop rendering directly).
    AttachToOutput(Arc<Mutex<Option<ImageData>>>),
    /// Detach from output and resume rendering directly.
    Detach,
    Close,
}

pub struct RenderLoopConfig {
    /// HACK(Runtime): If true, this render loop calls `update_variables()` each frame to drive time.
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

/// Manages a render thread that blits to a wgpu surface.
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
        let _ = self.sender.send(message); // TODO(Runtime) don't ignore error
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
                    surface_config.width = size.width();
                    surface_config.height = size.height();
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
                let size = ImageSize::new_clamped(viewport.w as u32, viewport.h as u32);
                (Some(viewport), size)
            }
            None => {
                let surface_size =
                    ImageSize::new_clamped(surface_config.width, surface_config.height);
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
                // See `60-Lock Contention and Image Preloading.md`.
                let bb_snapshot = if config.is_time_driver {
                    let mut bb = blackboard.lock().unwrap_or_else(|e| e.into_inner());
                    if let Err(error) = rt.update_variables(&mut *bb) {
                        // Keep rendering: a frame with stale time beats a frozen window.
                        tracing::error!("Variable update error: {error}");
                    }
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
        // CPU-only nodes like VideoPlayer need the upload path. See `66-Video Playback Node.md`.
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
            BlitSettings {
                dst_rect: blit_rect.unwrap_or(Rect::from_size(ImageSize::new_clamped(
                    surface_texture.texture.width(),
                    surface_texture.texture.height(),
                ))),
                filter: wgpu::FilterMode::Linear,
                src_is_srgb: true,
            },
        );
        // A detached thread has no caller to return this to. Skipping `present()` leaves
        // the previous frame on screen; dropping `surface_texture` unpresented discards it.
        if let Err(error) = rt.wgpu().submit(encoder) {
            tracing::error!("Failed to submit the output blit: {error}");
            continue;
        }
        // `present` moved onto the queue in wgpu 30, but it still blocks for
        // vsync under `Fifo` - so take a clone of the queue handle and release
        // the runtime lock *before* presenting, as this loop always has.
        // See `60-Lock Contention and Image Preloading.md`.
        let queue = rt.wgpu().queue.clone();
        drop(rt);

        queue.present(surface_texture);
    }
}

/// Returns the render size and, when the constraint forces letterboxing, the blit rect.
fn apply_size_constraint(
    constraint: &SizeConstraint,
    surface_size: ImageSize,
) -> (Option<Rect<f32>>, ImageSize) {
    match constraint {
        SizeConstraint::None => (None, surface_size),
        // No clamping needed: an `ImageSize` is at least 1x1 by construction.
        SizeConstraint::ForceSize(size) => {
            let blit_rect = letterbox_rect_from_size(*size, surface_size);
            (Some(blit_rect), *size)
        }
        SizeConstraint::ForceAspectRatio(ratio) => {
            let surface_aspect = surface_size.aspect_ratio();
            let render_size = if surface_aspect > *ratio {
                // Surface is wider than desired: fit height, shrink width
                ImageSize::new_clamped(
                    (surface_size.height() as f32 * ratio).round() as u32,
                    surface_size.height(),
                )
            } else {
                // Surface is taller than desired: fit width, shrink height
                ImageSize::new_clamped(
                    surface_size.width(),
                    (surface_size.width() as f32 / ratio).round() as u32,
                )
            };
            let blit_rect = letterbox_rect_from_size(render_size, surface_size);
            (Some(blit_rect), render_size)
        }
    }
}

fn letterbox_rect_from_size(image_size: ImageSize, surface_size: ImageSize) -> Rect<f32> {
    ResizePlacement::Fit.destination_rect(image_size.aspect_ratio(), Rect::from_size(surface_size))
}

/// Compute a centered rect inside `viewport` that preserves the image's aspect ratio.
pub fn letterbox_rect(image_data: &ImageData, viewport: &Rect<f32>) -> Rect<f32> {
    let image_size = match image_data.size() {
        Ok(size) => size,
        Err(_) => return *viewport,
    };
    ResizePlacement::Fit.destination_rect(image_size.aspect_ratio(), *viewport)
}
