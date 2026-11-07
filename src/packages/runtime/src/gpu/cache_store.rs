use crate::gpu::mipmap_pipeline::MipmapPipeline;
use crate::gpu::texture_blitter::TextureBlitter;
use crate::prelude::*;
use derivative::Derivative;
use std::sync::{Mutex, Weak};
use tracing::debug;
use utils::lock;

pub fn max_mip_levels(size: ImageSize) -> u32 {
    // No zero guard needed: `ImageSize` is at least 1x1 by construction.
    let max_dim = size.width().max(size.height());
    (max_dim as f32).log2().floor() as u32 + 1
}

/// What a texture is allocated for; the free list matches it exactly.
///
/// **Mipmap contract**: Any texture with `mip_level_count > 1` MUST have its mipmaps regenerated
/// after every write: whatever writes one calls `generate_mipmaps()` (grep it for the current
/// write paths). See `24-Mipmap Generation and LOD Bias.md`.
// TODO(GPU) Consider a typestate pattern where `acquire_texture()` returns a `DirtyTexture` that must be converted to `PooledTexture` via `generate_mipmaps()`, making it a compile-time error to forget mipmap generation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextureSpec {
    pub size: ImageSize,
    pub format: wgpu::TextureFormat,
    pub usage: wgpu::TextureUsages,
    pub mip_level_count: u32,
}

/// What a buffer is allocated for; the free list matches it exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BufferSpec {
    pub size: wgpu::BufferAddress,
    pub usage: wgpu::BufferUsages,
}

/// How many pulls an entry nobody reads survives.
// TODO(Runtime) A provisional bound, replaced (not extended) by step 3c's
// measured memory budget and LRU with pinning: without any bound, every
// size a graph was ever rendered at would stay in VRAM.
const ENTRY_LIFETIME_IN_PULLS: u64 = 120;

/// The runtime's one memory manager, shared by every simulation and by the
/// threads that instantiate them: the published op outputs by key, the free
/// lists of textures and buffers, and the pipelines the blit and the mipmap
/// generation build per format. Cheap to clone. Its lock is held for a
/// lookup or an insert only: an allocation or a pipeline is created outside
/// it, after a miss. See `219-Cache Store.md`.
#[derive(Clone, Default, Derivative)]
#[derivative(Debug)]
pub struct CacheStore {
    #[derivative(Debug = "ignore")]
    contents: Arc<Mutex<Contents>>,
}

#[derive(Default)]
struct Contents {
    entries: HashMap<Key, Entry>,
    /// The pull the runtime is in: what an entry published outside any pull
    /// (an instantiation's warm-up) is stamped with.
    current_pull: PullId,
    free_textures: HashMap<TextureSpec, Vec<wgpu::Texture>>,
    free_buffers: HashMap<BufferSpec, Vec<wgpu::Buffer>>,
    blitters: HashMap<wgpu::TextureFormat, Arc<TextureBlitter>>,
    mipmap_pipelines: HashMap<wgpu::TextureFormat, Arc<MipmapPipeline>>,
}

struct Entry {
    outputs: Arc<KeyedOutputs>,
    last_used: PullId,
}

impl CacheStore {
    /// The published outputs under `key`, marked as used this pull.
    pub fn entry(&self, key: Key) -> Option<Arc<KeyedOutputs>> {
        let mut contents = lock(&self.contents);
        let pull = contents.current_pull;
        let entry = contents.entries.get_mut(&key)?;
        entry.last_used = pull;
        Some(entry.outputs.clone())
    }

    /// Whether outputs are published under `key`, marking them as used.
    pub fn contains(&self, key: Key) -> bool {
        self.entry(key).is_some()
    }

    /// Keeps `outputs` for whoever asks for their key next, this pull or a
    /// later one, in this simulation or another.
    pub fn publish(&self, outputs: Arc<KeyedOutputs>) {
        let mut contents = lock(&self.contents);
        let last_used = contents.current_pull;
        contents
            .entries
            .insert(outputs.key, Entry { outputs, last_used });
    }

    pub fn begin_pull(&self, pull: PullId) {
        lock(&self.contents).current_pull = pull;
    }

    /// Drops the entries nobody read for `ENTRY_LIFETIME_IN_PULLS`; whoever
    /// still holds their outputs keeps them.
    pub fn sweep(&self) {
        let mut contents = lock(&self.contents);
        let PullId(current) = contents.current_pull;
        contents
            .entries
            .retain(|_, entry| entry.last_used.0 + ENTRY_LIFETIME_IN_PULLS >= current);
    }

    /// A texture of `spec`, from the free list or new. Its contents are
    /// whatever its last user left: treat them as garbage.
    pub fn acquire_texture(&self, device: &wgpu::Device, spec: &TextureSpec) -> PooledTexture {
        let free = lock(&self.contents)
            .free_textures
            .get_mut(spec)
            .and_then(Vec::pop);
        let texture = free.unwrap_or_else(|| {
            debug!(
                "Creating a texture ({}x{}, {:?})",
                spec.size.width(),
                spec.size.height(),
                spec.format
            );
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("PooledTexture"),
                size: wgpu::Extent3d {
                    width: spec.size.width(),
                    height: spec.size.height(),
                    depth_or_array_layers: 1,
                },
                mip_level_count: spec.mip_level_count,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: spec.format,
                usage: spec.usage,
                view_formats: &[],
            })
        });
        PooledTexture(Arc::new(Pooled {
            allocation: texture,
            spec: *spec,
            store: Arc::downgrade(&self.contents),
        }))
    }

    /// A buffer of `spec`, from the free list or new. Its contents are
    /// whatever its last user left.
    pub fn acquire_buffer(&self, device: &wgpu::Device, spec: &BufferSpec) -> PooledBuffer {
        let free = lock(&self.contents)
            .free_buffers
            .get_mut(spec)
            .and_then(Vec::pop);
        let buffer = free.unwrap_or_else(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PooledBuffer"),
                size: spec.size,
                usage: spec.usage,
                mapped_at_creation: false,
            })
        });
        PooledBuffer(Arc::new(Pooled {
            allocation: buffer,
            spec: *spec,
            store: Arc::downgrade(&self.contents),
        }))
    }

    /// The blitter writing to `format`: compiling its shader and pipeline is
    /// expensive, so it is built once per format.
    pub fn blitter(
        &self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Arc<TextureBlitter> {
        if let Some(blitter) = lock(&self.contents).blitters.get(&format) {
            return blitter.clone();
        }
        let blitter = Arc::new(TextureBlitter::new(device, format));
        lock(&self.contents)
            .blitters
            .entry(format)
            .or_insert(blitter)
            .clone()
    }

    /// The pipeline generating `format`'s mipmaps, built once per format.
    pub fn mipmap_pipeline(
        &self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Arc<MipmapPipeline> {
        if let Some(pipeline) = lock(&self.contents).mipmap_pipelines.get(&format) {
            return pipeline.clone();
        }
        let pipeline = Arc::new(MipmapPipeline::new(device, format));
        lock(&self.contents)
            .mipmap_pipelines
            .entry(format)
            .or_insert(pipeline)
            .clone()
    }

    /// Drops everything the store holds; allocations still held elsewhere live
    /// on, and are dropped rather than returned when they are released.
    pub fn clear(&self) {
        let mut contents = lock(&self.contents);
        debug!(
            "Clearing the cache store ({} free textures)",
            contents.free_textures.values().map(Vec::len).sum::<usize>()
        );
        *contents = Contents::default();
    }
}

/// An allocation lent by the [`CacheStore`]: back on its free list when the
/// last clone drops. Holding a clone is what keeps it out of reuse - the
/// lease any holder outside the executor needs (the preview's image, a
/// frame-history ring, a readback in flight).
#[derive(Derivative)]
#[derivative(Debug)]
struct Pooled<Allocation: PooledAllocation> {
    allocation: Allocation,
    spec: Allocation::Spec,
    #[derivative(Debug = "ignore")]
    store: Weak<Mutex<Contents>>,
}

trait PooledAllocation: Clone + std::fmt::Debug {
    type Spec: Copy + std::fmt::Debug;
    fn free_list(contents: &mut Contents, spec: Self::Spec) -> &mut Vec<Self>;
}

impl PooledAllocation for wgpu::Texture {
    type Spec = TextureSpec;
    fn free_list(contents: &mut Contents, spec: TextureSpec) -> &mut Vec<Self> {
        contents.free_textures.entry(spec).or_default()
    }
}

impl PooledAllocation for wgpu::Buffer {
    type Spec = BufferSpec;
    fn free_list(contents: &mut Contents, spec: BufferSpec) -> &mut Vec<Self> {
        contents.free_buffers.entry(spec).or_default()
    }
}

impl<Allocation: PooledAllocation> Drop for Pooled<Allocation> {
    fn drop(&mut self) {
        // A store cleared or gone since: the allocation is simply dropped.
        if let Some(store) = self.store.upgrade() {
            Allocation::free_list(&mut lock(&store), self.spec).push(self.allocation.clone());
        }
    }
}

/// A texture lent by the [`CacheStore`]. Cheap to clone.
#[derive(Clone, Debug)]
pub struct PooledTexture(Arc<Pooled<wgpu::Texture>>);

impl std::ops::Deref for PooledTexture {
    type Target = wgpu::Texture;
    fn deref(&self) -> &wgpu::Texture {
        &self.0.allocation
    }
}

/// A buffer lent by the [`CacheStore`]. Cheap to clone.
#[derive(Clone, Debug)]
pub struct PooledBuffer(Arc<Pooled<wgpu::Buffer>>);

impl std::ops::Deref for PooledBuffer {
    type Target = wgpu::Buffer;
    fn deref(&self) -> &wgpu::Buffer {
        &self.0.allocation
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Runtime;

    #[test]
    fn a_released_texture_is_the_next_acquire_of_its_spec() {
        let runtime = Runtime::new_headless().unwrap();
        let device = &runtime.gpu().device;
        let store = CacheStore::default();
        let spec = TextureSpec {
            size: ImageSize::new(4, 4).unwrap(),
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            mip_level_count: 1,
        };
        let first = store.acquire_texture(device, &spec);
        let held = store.acquire_texture(device, &spec);
        assert_ne!(*first, *held);
        let released = (*first).clone();
        drop(first);
        assert_eq!(*store.acquire_texture(device, &spec), released);
    }
}
