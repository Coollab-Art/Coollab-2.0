use crate::audio::AudioLeases;
use crate::files::Files;
use crate::gpu::wgpu_context::GpuDevice;
use crate::graph::{LoadedExecutable, SimulationState};
use crate::prelude::*;
use crate::simulation::Simulation;
use crate::value_store::ValueStore;

/// What instantiating a simulation needs, clonable to any thread: the
/// `Runtime` stays on the thread that renders, and hands this to the task
/// that compiles. Instantiating on a worker is what keeps the
/// shader compiles off the UI thread
/// (`217-Instantiation Off the UI Thread.md`).
///
/// Stamped with the device generation it was taken under: a simulation
/// built through it after a device loss is refused at render. Carries the
/// files root it was taken with, which the warm-up reads files under.
#[derive(Debug, Clone)]
pub struct RuntimeHandle {
    gpu: GpuDevice,
    audio: AudioLeases,
    store: CacheStore,
    files: Files,
}

impl RuntimeHandle {
    pub(crate) fn new(gpu: GpuDevice, audio: AudioLeases, store: CacheStore, files: Files) -> Self {
        Self {
            gpu,
            audio,
            store,
            files,
        }
    }

    /// Instantiates `executable` into a simulation of its own, for its owner
    /// to step and render: plans every function, and builds every shader
    /// module and pipeline the executable's constants determine, so the first
    /// render finds them ready. Leases the audio input if the executable
    /// reads it.
    #[instrument(skip_all)]
    pub fn instantiate(&self, executable: Arc<Executable>) -> Result<Simulation> {
        let audio = executable
            .max_audio_input_duration()
            .map(|duration| self.audio.lease(duration));
        let values = ValueStore::seeded(&executable)?;
        let mut state = SimulationState::new();
        let loaded = LoadedExecutable::load(self, executable, &mut state)?;
        Ok(Simulation::new(
            loaded,
            state,
            values,
            self.gpu.generation,
            audio,
        ))
    }

    pub(crate) fn gpu(&self) -> &GpuDevice {
        &self.gpu
    }

    /// What the warm-up publishes into.
    pub(crate) fn store(&self) -> &CacheStore {
        &self.store
    }

    /// The files the warm-up reads, a relative path under their root.
    pub(crate) fn files(&self) -> &Files {
        &self.files
    }
}
