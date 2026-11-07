use crate::audio::AudioLeases;
use crate::gpu::wgpu_context::GpuDevice;
use crate::graph::RtFunction;
use crate::prelude::*;
use crate::simulation::Simulation;

/// What instantiating a simulation needs, clonable to any thread: the
/// `Runtime` stays on the thread that renders, and hands this to the task
/// that compiles. Instantiating on a worker is what keeps the
/// shader compiles off the UI thread (`217-Instantiation Off the UI
/// Thread.md`).
/// Stamped with the device generation it was taken under: a simulation
/// built through it after a device loss is refused at render.
#[derive(Debug, Clone)]
pub struct RuntimeHandle {
    gpu: GpuDevice,
    audio: AudioLeases,
}

impl RuntimeHandle {
    pub(crate) fn new(gpu: GpuDevice, audio: AudioLeases) -> Self {
        Self { gpu, audio }
    }

    /// Instantiates `desc` into a simulation of its own, for its owner to
    /// step and render: builds every op, and every shader module and
    /// pipeline the function's constants determine, so the first render
    /// finds them ready. Leases the audio input if the function reads it.
    #[instrument(level = "debug", skip_all)]
    pub fn instantiate(&self, desc: Arc<RtFunctionDesc>) -> Result<Simulation> {
        // The runtime consumes the generated `RtFunctionDesc`; a frontend builds
        // the `IrGraph` that `compiler::ir::codegen` turns into this desc.
        // See `85-IrGraph and OpList.md`.
        let audio = desc
            .max_audio_input_duration()
            .map(|duration| self.audio.lease(duration));
        let function = RtFunction::new(&self.gpu, desc)?;
        Ok(Simulation::new(function, self.gpu.generation, audio))
    }
}
