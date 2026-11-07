//! `GpuContext`'s `resolve_*` pin readers are inherent methods contributed by
//! the private `resolve` submodule - nothing is re-exported from it.

mod resolve;

use crate::audio::AudioCapture;
use crate::gpu::texture_blitter::TextureBlitter;
use crate::prelude::*;
use std::path::Path;
use variables::prelude::VariableStore;

/// GPU resources for texture-oriented `ImageData` operations (upload, resize,
/// readback), and the frame encoder they record into. From
/// `GpuContext::texture_context` in an op, `Runtime::with_frame` outside a pull.
pub struct TextureContext<'a> {
    pub gpu: &'a GpuDevice,
    pub store: &'a CacheStore,
    pub frame: &'a mut FrameEncoder,
}

impl TextureContext<'_> {
    /// Ops get textures from here, never `device.create_texture()`.
    pub fn acquire_texture(&self, spec: &TextureSpec) -> Result<PooledTexture> {
        self.store.acquire_texture(self.gpu, spec)
    }

    pub fn blitter(&self, format: wgpu::TextureFormat) -> Arc<TextureBlitter> {
        self.store.blitter(&self.gpu.device, format)
    }

    /// No-op for a texture with a single mip level.
    pub fn generate_mipmaps(&mut self, texture: &wgpu::Texture) {
        if texture.mip_level_count() <= 1 {
            return;
        }
        self.store
            .mipmap_pipeline(&self.gpu.device, texture.format())
            .generate(&self.gpu.device, self.frame.encoder(), texture);
    }
}

/// What a pull runs in, shared by every op and every function it calls.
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
    /// Where every GPU command of the pull is recorded: an op never creates
    /// an encoder or calls `queue.write_*` itself.
    pub frame: &'a mut FrameEncoder,
    pub store: &'a CacheStore,
    pub audio_capture: Option<&'a AudioCapture>,
    /// What a relative file path resolves against; `None`: the working
    /// directory.
    pub files_root: Option<&'a Path>,
}

impl SharedContext<'_> {
    /// Reborrow all fields with a shorter lifetime.
    pub fn reborrow(&mut self) -> SharedContext<'_> {
        SharedContext {
            gpu: self.gpu,
            pull: self.pull,
            variables: self.variables,
            render_size: self.render_size,
            frame: self.frame,
            store: self.store,
            audio_capture: self.audio_capture,
            files_root: self.files_root,
        }
    }
}

/// Context passed to each operation's `execute`: the pull's shared context,
/// the function's frame-history rings, and this operation's inputs
/// (`OpInputs`), which it resolves through the `resolve_*` methods. See
/// `85-IrGraph and OpList.md`.
pub struct GpuContext<'a> {
    pub shared: SharedContext<'a>,
    pub frame_histories: &'a mut FrameHistoryStore,
    pub inputs: OpInputs<'a>,
    /// The running op's key.
    op_key: Key,
}

impl<'a> GpuContext<'a> {
    pub fn new(
        shared: SharedContext<'a>,
        frame_histories: &'a mut FrameHistoryStore,
        inputs: OpInputs<'a>,
        op_key: Key,
    ) -> Self {
        Self {
            shared,
            frame_histories,
            inputs,
            op_key,
        }
    }

    /// The key of the running op's output at `index`: what an image the op
    /// makes is identified by.
    pub fn output_key(&self, index: usize) -> Key {
        Key::of(&(self.op_key, index))
    }

    pub fn texture_context(&mut self) -> TextureContext<'_> {
        TextureContext {
            gpu: self.shared.gpu,
            store: self.shared.store,
            frame: self.shared.frame,
        }
    }

    /// Ops get textures from here, never `device.create_texture()`.
    pub fn acquire_texture(&mut self, spec: &TextureSpec) -> Result<PooledTexture> {
        self.texture_context().acquire_texture(spec)
    }

    /// A buffer from the free list, holding `bytes` once the frame's upload
    /// ran. `usage` is what the buffer is bound as; `COPY_DST` is added.
    pub fn upload_buffer(
        &mut self,
        usage: wgpu::BufferUsages,
        bytes: &[u8],
    ) -> Result<PooledBuffer> {
        let buffer = self.shared.store.acquire_buffer(
            self.shared.gpu,
            &BufferSpec {
                size: padded_buffer_size(bytes.len()),
                usage: usage | wgpu::BufferUsages::COPY_DST,
            },
        )?;
        self.shared.frame.write_buffer(&buffer, bytes)?;
        Ok(buffer)
    }

    pub fn generate_mipmaps(&mut self, texture: &wgpu::Texture) {
        self.texture_context().generate_mipmaps(texture);
    }
}
