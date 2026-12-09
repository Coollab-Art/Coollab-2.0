use crate::gpu::wgpu_context::{DeviceGeneration, GpuDevice};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The frames an app submitted that the GPU has not finished yet: what paces
/// an app when no display does. A window's present waits for the GPU; a
/// hidden or minimized window presents nothing, so without this an app
/// submits frames faster than a heavy graph renders, and everything they
/// hold (staging memory, uniforms, bind groups) piles up until the GPU runs
/// out of memory.
#[derive(Debug, Default)]
pub struct FramesInFlight {
    /// One per frame, set once the GPU finished it, in submission order.
    pending: VecDeque<Arc<AtomicBool>>,
    /// The device the pending frames were submitted to: a recreated one
    /// finishes none of them.
    generation: Option<DeviceGeneration>,
}

impl FramesInFlight {
    /// Marks the end of a frame's GPU work: it is finished once the GPU has
    /// run everything submitted so far.
    pub fn end_frame(&mut self, gpu: &GpuDevice) {
        self.forget_another_device(gpu);
        let done = Arc::new(AtomicBool::new(false));
        let set_done = Arc::clone(&done);
        gpu.queue
            .on_submitted_work_done(move || set_done.store(true, Ordering::Release));
        self.pending.push_back(done);
    }

    /// How many frames ended on `gpu` it has not finished, as of the last
    /// device poll, which is what delivers their completion.
    pub fn count(&mut self, gpu: &GpuDevice) -> usize {
        self.forget_another_device(gpu);
        self.pending.retain(|done| !done.load(Ordering::Acquire));
        self.pending.len()
    }

    fn forget_another_device(&mut self, gpu: &GpuDevice) {
        if self.generation != Some(gpu.generation) {
            self.pending.clear();
            self.generation = Some(gpu.generation);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;

    #[test]
    fn a_frame_stays_in_flight_until_the_gpu_finished_it() {
        let runtime = Runtime::new_headless().unwrap();
        let gpu = runtime.gpu();
        let mut frames = FramesInFlight::default();
        // An idle queue finishes a frame at once: each submits work.
        for _ in 0..2 {
            gpu.submit(gpu.device.create_command_encoder(&Default::default()))
                .unwrap();
            frames.end_frame(gpu);
        }
        assert_eq!(frames.count(gpu), 2);
        gpu.wait_until_idle().unwrap();
        assert_eq!(frames.count(gpu), 0);
    }
}
