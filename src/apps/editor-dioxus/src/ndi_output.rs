// See `63-NDI Output.md`.
use runtime::ndi::{NdiLibrary, NdiSender};
use runtime::{ImageData, PendingImageReadback, ReadbackData, Runtime};
use runtime_desc::output_configuration::{OutputConfig, OutputId, OutputKind};
use runtime_desc::prelude::{InterpolationFilter, ResizeBehaviour, ResizePlacement};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use utils::ImageSize;
use variables::prelude::Blackboard;

/// Messages sent to the NDI render thread.
pub enum NdiMessage {
    UpdateConfig {
        name: String,
        render_size: ImageSize,
        framerate: f64,
    },
    Close,
}

/// Handle kept on the main thread to manage an NDI output.
/// Parallel to `OutputWindow` - delegates rendering to a dedicated thread.
pub struct NdiOutput {
    output_id: OutputId,
    sender: mpsc::Sender<NdiMessage>,
    last_frame: Arc<Mutex<Option<ImageData>>>,
    last_name: String,
    last_render_size: ImageSize,
    last_framerate: f64,
}

impl NdiOutput {
    #[allow(clippy::too_many_arguments)] // All args are independent infrastructure handles, no natural sub-grouping
    pub fn new(
        ndi_library: &NdiLibrary,
        runtime: Arc<Mutex<Runtime>>,
        blackboard: Arc<Mutex<Blackboard>>,
        output_id: OutputId,
        name: &str,
        is_time_driver: bool,
        render_size: ImageSize,
        framerate: f64,
    ) -> utils::Result<Self> {
        // NDI always uses clock_video = true: NDI handles frame pacing internally.
        let ndi_sender = ndi_library.create_sender(name, true)?;
        let ndi_library = ndi_library.clone();
        let last_frame = Arc::new(Mutex::new(None));
        let (sender, receiver) = mpsc::channel();
        let name = name.to_owned();
        let thread_name = name.clone();

        let thread_last_frame = last_frame.clone();
        std::thread::Builder::new()
            .name(format!("NDI output '{name}'"))
            .spawn(move || {
                run_ndi_thread(
                    ndi_library,
                    ndi_sender,
                    runtime,
                    blackboard,
                    receiver,
                    is_time_driver,
                    thread_last_frame,
                    thread_name,
                    render_size,
                    framerate,
                );
            })?;

        Ok(Self {
            output_id,
            sender,
            last_frame,
            last_name: name,
            last_render_size: render_size,
            last_framerate: framerate,
        })
    }

    pub fn output_id(&self) -> OutputId {
        self.output_id
    }

    pub fn last_frame(&self) -> &Arc<Mutex<Option<ImageData>>> {
        &self.last_frame
    }

    pub fn close(&self) {
        let _ = self.sender.send(NdiMessage::Close);
    }

    pub fn apply_config(&mut self, config: &OutputConfig) {
        let OutputKind::Ndi { size, framerate } = &config.kind else {
            return;
        };
        if config.name == self.last_name
            && *size == self.last_render_size
            && (*framerate - self.last_framerate).abs() < 0.001
        {
            return;
        }
        self.last_name = config.name.clone();
        self.last_render_size = *size;
        self.last_framerate = *framerate;
        let _ = self.sender.send(NdiMessage::UpdateConfig {
            name: config.name.clone(),
            render_size: *size,
            framerate: *framerate,
        });
    }
}

#[allow(clippy::too_many_arguments)] // All args are independent infrastructure handles, no natural sub-grouping
fn run_ndi_thread(
    ndi_library: NdiLibrary,
    mut ndi_sender: NdiSender,
    runtime: Arc<Mutex<Runtime>>,
    blackboard: Arc<Mutex<Blackboard>>,
    receiver: mpsc::Receiver<NdiMessage>,
    is_time_driver: bool,
    last_frame: Arc<Mutex<Option<ImageData>>>,
    initial_name: String,
    initial_render_size: ImageSize,
    initial_framerate: f64,
) {
    let mut name = initial_name;
    let mut render_size = initial_render_size;
    let mut framerate = initial_framerate;
    let mut pending_readback: Option<PendingImageReadback> = None;

    let (mut frame_rate_numerator, mut frame_rate_denominator) = fps_to_fraction(framerate);

    loop {
        // 1. Process messages
        while let Ok(message) = receiver.try_recv() {
            match message {
                NdiMessage::UpdateConfig {
                    name: new_name,
                    render_size: new_size,
                    framerate: new_framerate,
                } => {
                    render_size = new_size;
                    // Recreate the sender when name or framerate changes, because
                    // NDI caches the rate internally from the first send_video call.
                    let name_changed = new_name != name;
                    let framerate_changed = (framerate - new_framerate).abs() > 0.001;
                    if name_changed || framerate_changed {
                        name = new_name;
                        framerate = new_framerate;
                        (frame_rate_numerator, frame_rate_denominator) = fps_to_fraction(framerate);
                        match ndi_library.create_sender(&name, true) {
                            Ok(new_sender) => ndi_sender = new_sender,
                            Err(error) => {
                                tracing::error!("Failed to recreate NDI sender: {error}")
                            }
                        }
                    }
                }
                NdiMessage::Close => return,
            }
        }

        // 2. Wait for previous frame's readback and send to NDI.
        if let Some(readback) = pending_readback.take() {
            let rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
            let result: utils::Result<ReadbackData> = readback.wait_and_read(&rt.wgpu().device);
            drop(rt);
            match result {
                Ok(data) => {
                    if let Err(error) = ndi_sender.send_video_frame(
                        &data.pixels,
                        data.size,
                        frame_rate_numerator,
                        frame_rate_denominator,
                    ) {
                        tracing::error!("NDI send error: {error}");
                    }
                }
                Err(error) => {
                    tracing::error!("NDI readback error: {error}");
                }
            }
        }

        // 3. Render current frame
        // Lock ordering: Runtime first, then Blackboard. See `60-Lock Contention and Image Preloading.md`.
        let mut rt = runtime.lock().unwrap_or_else(|e| e.into_inner());
        let blackboard_snapshot = if is_time_driver {
            let mut bb = blackboard.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(error) = rt.update_variables(&mut *bb) {
                tracing::error!("NDI variable update error: {error}");
            }
            bb.clone()
        } else {
            let bb = blackboard.lock().unwrap_or_else(|e| e.into_inner());
            bb.clone()
        };
        let image_data = match rt.render(&blackboard_snapshot, render_size) {
            Ok(data) => data,
            Err(error) => {
                tracing::error!("NDI render error: {error}");
                drop(rt);
                continue;
            }
        };

        // TODO(NDI) this should already be at the right resolution when we call runtime.render(resolution)
        // Resize to the target NDI resolution if the rendered image differs
        // (e.g. CPU nodes like VideoPlayer produce at their native resolution).
        // Upload to GPU first so resized() takes the fast GPU blit path
        // instead of the slow CPU image::imageops::resize path.
        // The upload would happen anyway during submit_image_readback.
        let image_data = match image_data.size() {
            Ok(size) if size != render_size => {
                let resize_behaviour = ResizeBehaviour {
                    placement: ResizePlacement::Fit,
                    filter: InterpolationFilter::Linear,
                };
                match rt.to_gpu_texture(&image_data) {
                    Ok(_) => {}
                    Err(error) => tracing::error!("NDI GPU upload error: {error}"),
                }
                match rt.resize_image(&image_data, render_size, resize_behaviour) {
                    Ok(resized) => resized,
                    Err(error) => {
                        tracing::error!("NDI resize error: {error}");
                        image_data
                    }
                }
            }
            _ => image_data,
        };

        // 4. Store frame for preview reuse
        if let Ok(mut frame) = last_frame.lock() {
            *frame = Some(image_data.clone());
        }

        // 5. Submit readback (non-blocking) - still holding Runtime lock for GPU access
        match rt.submit_image_readback(&image_data) {
            Ok(readback) => {
                pending_readback = Some(readback);
            }
            Err(error) => {
                tracing::error!("NDI submit readback error: {error}");
            }
        }
        drop(rt);
    }
}

/// Convert FPS to an integer fraction for NDI.
/// Common broadcast rates get NTSC-friendly fractions.
fn fps_to_fraction(fps: f64) -> (u32, u32) {
    // Common NTSC rates
    if (fps - 29.97).abs() < 0.1 {
        return (30000, 1001);
    }
    if (fps - 59.94).abs() < 0.1 {
        return (60000, 1001);
    }
    if (fps - 23.976).abs() < 0.1 {
        return (24000, 1001);
    }
    // Integer rates
    let rounded = fps.round() as u32;
    if rounded > 0 {
        (rounded * 1000, 1000)
    } else {
        (30000, 1000) // fallback
    }
}
