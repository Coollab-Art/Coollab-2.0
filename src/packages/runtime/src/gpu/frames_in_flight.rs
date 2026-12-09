use crate::gpu::wgpu_context::{DeviceGeneration, GpuDevice};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The frames an app submitted that the GPU has not finished yet: what paces
/// an app when no display does. A window's present waits for the GPU; a
/// hidden or minimized window presents nothing, so an app that renders anyway
/// submits frames faster than a heavy graph renders, and everything they hold
/// (staging memory, uniforms, bind groups) piles up until the GPU runs out of
/// memory. Such an app skips a frame's GPU work while [`Self::has_room`] says
/// no, never waiting for the GPU on its UI thread.
#[derive(Debug, Default)]
pub struct FramesInFlight {
    /// Counted down by the GPU's callback as it finishes each.
    unfinished: Arc<AtomicUsize>,
    /// The device the frames were submitted to: a recreated one finishes
    /// none of them.
    generation: Option<DeviceGeneration>,
}

impl FramesInFlight {
    /// How many frames may wait for the GPU, as a window's swap chain allows.
    pub const MAX: usize = 2;

    /// Marks the end of a frame's GPU work: it is finished once the GPU has
    /// run everything submitted so far.
    pub fn end_frame(&mut self, gpu: &GpuDevice) {
        self.forget_another_device(gpu);
        self.unfinished.fetch_add(1, Ordering::AcqRel);
        let unfinished = Arc::clone(&self.unfinished);
        gpu.queue.on_submitted_work_done(move || {
            unfinished.fetch_sub(1, Ordering::AcqRel);
        });
    }

    /// Whether a frame may submit GPU work: fewer than [`Self::MAX`] frames
    /// ended on `gpu` are unfinished, as of the last device poll, which is
    /// what delivers their completion.
    pub fn has_room(&mut self, gpu: &GpuDevice) -> bool {
        self.forget_another_device(gpu);
        self.unfinished.load(Ordering::Acquire) < Self::MAX
    }

    fn forget_another_device(&mut self, gpu: &GpuDevice) {
        if self.generation != Some(gpu.generation) {
            // The old device's callbacks count down the old counter.
            self.unfinished = Arc::default();
            self.generation = Some(gpu.generation);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;

    #[test]
    fn frames_the_gpu_finished_leave_room() {
        let runtime = Runtime::new_headless().unwrap();
        let gpu = runtime.gpu();
        let mut frames = FramesInFlight::default();
        for _ in 0..=FramesInFlight::MAX {
            gpu.submit(gpu.device.create_command_encoder(&Default::default()))
                .unwrap();
            frames.end_frame(gpu);
        }
        gpu.wait_until_idle().unwrap();
        assert!(frames.has_room(gpu));
        assert_eq!(frames.unfinished.load(Ordering::Acquire), 0);
    }
}
