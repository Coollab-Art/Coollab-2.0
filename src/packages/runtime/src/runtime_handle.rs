use crate::audio::AudioLeases;
use crate::files::Files;
use crate::gpu::wgpu_context::GpuDevice;
use crate::graph::{LoadedExecutable, SimulationState};
use crate::image_data::{COLOR_TEXTURE_FORMATS, renders_as_float};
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

    /// Builds the blitter of every colour format an image is stored in that
    /// a blit can write, so a conversion finds its own ready: each is a
    /// pipeline compile - 400 ms through a Vulkan driver, which the first
    /// frame converting into its format, on the UI thread, would wait for
    /// (report `2026-12-07-83fa591e`). Slow: for a worker, once per device.
    #[instrument(skip_all)]
    pub fn build_blitters(&self) -> Result<()> {
        let features = self.gpu.device.features();
        for format in COLOR_TEXTURE_FORMATS {
            if renders_as_float(format, features) {
                self.store.blitter(&self.gpu, format)?;
            }
        }
        Ok(())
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

#[cfg(test)]
mod tests {
    use crate::Runtime;
    use crate::gpu::texture_blitter::TextureBlitter;
    use crate::prelude::*;

    /// A frame's blit into any common format finds its blitter built ahead.
    #[test]
    fn a_blit_finds_its_blitter_built_ahead() {
        let runtime = Runtime::new_headless().unwrap();
        let handle = runtime.handle();
        handle.build_blitters().unwrap();
        for format in [
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureFormat::R32Float,
        ] {
            // `blitter`'s own key.
            (handle.store)
                .memo::<TextureBlitter>(Key::of(&format), || {
                    panic!("the blitter of {format:?} was not built ahead")
                })
                .unwrap();
        }
    }
}
