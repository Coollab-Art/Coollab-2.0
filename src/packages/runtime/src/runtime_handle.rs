use crate::audio::AudioLeases;
use crate::files::Files;
use crate::gpu::wgpu_context::GpuDevice;
use crate::graph::{LoadedExecutable, SimulationState};
use crate::image_data::{COLOR_TEXTURE_FORMATS, renders_as_float};
use crate::prelude::*;
use crate::simulation::Simulation;
use crate::value_store::ValueStore;
use utils::debug_assert_off_ui_thread;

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

    /// The colour formats an image is stored in that a blit can write on
    /// this device, the most common first: the blitters
    /// [`Self::build_blitter`] builds ahead.
    pub fn blitter_formats(&self) -> Vec<wgpu::TextureFormat> {
        let features = self.gpu.device.features();
        (COLOR_TEXTURE_FORMATS.into_iter())
            .filter(|format| renders_as_float(*format, features))
            .collect()
    }

    /// Builds `format`'s blitter, which a frame converting into it then
    /// finds ready. Slow, a pipeline compile: off the UI thread.
    // 400 ms through a Vulkan driver, which the first frame converting into the format waited
    // for (report `2026-12-07-83fa591e`).
    #[instrument(skip_all)]
    pub fn build_blitter(&self, format: wgpu::TextureFormat) -> Result<()> {
        debug_assert_off_ui_thread("building a blitter");
        self.store.blitter(&self.gpu, format)?;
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

    /// A frame's blit into any common format finds its blitter built ahead.
    #[test]
    fn a_blit_finds_its_blitter_built_ahead() {
        let runtime = Runtime::new_headless().unwrap();
        let handle = runtime.handle();
        for format in handle.blitter_formats() {
            handle.build_blitter(format).unwrap();
        }
        for format in [
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureFormat::R32Float,
        ] {
            assert!(handle.store.has_blitter(format), "{format:?}");
        }
    }
}
