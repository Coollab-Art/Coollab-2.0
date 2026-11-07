use crate::audio::AudioLeases;
use crate::gpu::wgpu_context::GpuDevice;
use crate::graph::{InstantiationContext, LoadedModule};
use crate::prelude::*;
use crate::simulation::Simulation;
use std::path::PathBuf;

/// What instantiating a simulation needs, clonable to any thread: the
/// `Runtime` stays on the thread that renders, and hands this to the task
/// that compiles. Instantiating on a worker is what keeps the
/// shader compiles off the UI thread (`217-Instantiation Off the UI
/// Thread.md`).
/// Stamped with the device generation it was taken under: a simulation
/// built through it after a device loss is refused at render. Carries the
/// files root it was taken with, which the warm-up reads files under.
#[derive(Debug, Clone)]
pub struct RuntimeHandle {
    gpu: GpuDevice,
    audio: AudioLeases,
    store: CacheStore,
    files_root: Option<PathBuf>,
}

impl RuntimeHandle {
    pub(crate) fn new(
        gpu: GpuDevice,
        audio: AudioLeases,
        store: CacheStore,
        files_root: Option<PathBuf>,
    ) -> Self {
        Self {
            gpu,
            audio,
            store,
            files_root,
        }
    }

    /// Instantiates `module` into a simulation of its own, for its owner to
    /// step and render: plans every function, and builds every shader module and
    /// pipeline the module's constants determine, so the first render finds
    /// them ready. Leases the audio input if the module reads it.
    #[instrument(level = "debug", skip_all)]
    pub fn instantiate(&self, module: Arc<Module>) -> Result<Simulation> {
        // The runtime consumes the generated `Module`; a frontend builds the
        // `IrGraph` that `compiler::compile` turns into it. See
        // `85-IrGraph and OpList.md`.
        let audio = module
            .max_audio_input_duration()
            .map(|duration| self.audio.lease(duration));
        let module = LoadedModule::load(
            &InstantiationContext {
                gpu: &self.gpu,
                store: &self.store,
                files_root: self.files_root.as_deref(),
            },
            module,
        )?;
        Ok(Simulation::new(module, self.gpu.generation, audio))
    }
}
