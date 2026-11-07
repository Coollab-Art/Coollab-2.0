//! `GpuContext`'s `resolve_*` pin readers are inherent methods contributed by
//! the private `resolve` submodule - nothing is re-exported from it.

mod resolve;

use crate::audio::AudioCapture;
use crate::gpu::mipmap_generator::MipmapGenerator;
use crate::gpu::texture_pool::TexturePool;
use crate::prelude::*;
use std::path::Path;
use variables::prelude::VariableStore;

/// GPU resources for texture-oriented `ImageData` operations (upload, resize,
/// readback), and the frame encoder they record into. From
/// `GpuContext::texture_context` in an op, `Runtime::with_frame` outside a pull.
pub struct TextureContext<'a> {
    pub gpu: &'a GpuDevice,
    pub texture_pool: &'a mut TexturePool,
    pub mipmap_generator: &'a mut MipmapGenerator,
    pub blitter_cache: &'a mut BlitterCache,
    pub frame: &'a mut FrameEncoder,
}

/// Shared resources that don't belong to any specific graph.
pub struct SharedContext<'a> {
    pub gpu: &'a GpuDevice,
    /// Which pull this is: what an op that must run every pull keys on.
    pub pull: PullId,
    pub variables: &'a dyn VariableStore,
    /// `None` for a graph whose output is a CPU value: there is no image
    /// being produced, so there is no size for `Source::RenderSize` to mean,
    /// and asking for one is an error rather than a made-up default. See
    /// `159-Text Snapshot Tests.md`.
    pub render_size: Option<ImageSize>,
    /// Where every GPU command of the pull is recorded.
    pub frame: &'a mut FrameEncoder,
    pub texture_pool: &'a mut TexturePool,
    pub flat_colors: &'a mut FlatColorLibrary,
    pub mipmap_generator: &'a mut MipmapGenerator,
    pub blitter_cache: &'a mut BlitterCache,
    pub audio_capture: Option<&'a AudioCapture>,
    /// What a relative file path resolves against; `None`: the working
    /// directory.
    pub files_root: Option<&'a Path>,
}

impl<'a> SharedContext<'a> {
    /// Reborrow all fields with a shorter lifetime.
    pub fn reborrow(&mut self) -> SharedContext<'_> {
        SharedContext {
            gpu: self.gpu,
            pull: self.pull,
            variables: self.variables,
            render_size: self.render_size,
            frame: self.frame,
            texture_pool: self.texture_pool,
            flat_colors: self.flat_colors,
            mipmap_generator: self.mipmap_generator,
            blitter_cache: self.blitter_cache,
            audio_capture: self.audio_capture,
            files_root: self.files_root,
        }
    }
}

/// Context passed to each operation's `execute`. Carries this operation's
/// resolved inputs (`OpInputs`) plus ambient GPU/resource state. The operation
/// resolves its own typed pins via the `resolve_*` methods. See
/// `85-IrGraph and OpList.md`.
pub struct GpuContext<'a> {
    pub gpu: &'a GpuDevice,
    pub pull: PullId,
    pub variables: &'a dyn VariableStore,
    /// `None` for a graph whose output is a CPU value - see `SharedContext`.
    pub render_size: Option<ImageSize>,
    /// Where every GPU command of the pull is recorded: an op never creates
    /// an encoder or calls `queue.write_*` itself.
    pub frame: &'a mut FrameEncoder,
    /// Ops must acquire textures from here, never `device.create_texture()`.
    pub texture_pool: &'a mut TexturePool,
    pub flat_colors: &'a mut FlatColorLibrary,
    pub frame_histories: &'a mut FrameHistoryStore,
    pub mipmap_generator: &'a mut MipmapGenerator,
    pub blitter_cache: &'a mut BlitterCache,
    pub audio_capture: Option<&'a AudioCapture>,
    pub files_root: Option<&'a Path>,
    pub inputs: OpInputs<'a>,
}

impl<'a> GpuContext<'a> {
    pub fn new(
        shared: SharedContext<'a>,
        frame_histories: &'a mut FrameHistoryStore,
        inputs: OpInputs<'a>,
    ) -> Self {
        Self {
            gpu: shared.gpu,
            pull: shared.pull,
            variables: shared.variables,
            render_size: shared.render_size,
            frame: shared.frame,
            texture_pool: shared.texture_pool,
            flat_colors: shared.flat_colors,
            mipmap_generator: shared.mipmap_generator,
            blitter_cache: shared.blitter_cache,
            frame_histories,
            audio_capture: shared.audio_capture,
            files_root: shared.files_root,
            inputs,
        }
    }

    pub fn texture_context(&mut self) -> TextureContext<'_> {
        TextureContext {
            gpu: self.gpu,
            texture_pool: self.texture_pool,
            mipmap_generator: self.mipmap_generator,
            blitter_cache: self.blitter_cache,
            frame: self.frame,
        }
    }

    pub fn generate_mipmaps(&mut self, texture: &wgpu::Texture) {
        self.mipmap_generator
            .generate(&self.gpu.device, self.frame.encoder(), texture);
    }

    pub fn shared_context(&mut self) -> SharedContext<'_> {
        SharedContext {
            gpu: self.gpu,
            pull: self.pull,
            variables: self.variables,
            render_size: self.render_size,
            frame: self.frame,
            texture_pool: self.texture_pool,
            flat_colors: self.flat_colors,
            mipmap_generator: self.mipmap_generator,
            blitter_cache: self.blitter_cache,
            audio_capture: self.audio_capture,
            files_root: self.files_root,
        }
    }
}
