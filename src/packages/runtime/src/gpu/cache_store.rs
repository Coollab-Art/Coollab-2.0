use crate::gpu::mipmap_pipeline::MipmapPipeline;
use crate::gpu::texture_blitter::TextureBlitter;
use crate::prelude::*;
use derivative::Derivative;
use std::hash::Hash;
use std::sync::{Mutex, Weak};
use tracing::debug;
use utils::lock;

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

/// What a buffer is allocated for; the free list matches it exactly, so
/// its size comes from [`padded_buffer_size`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BufferSpec {
    pub size: wgpu::BufferAddress,
    pub usage: wgpu::BufferUsages,
}

/// The size of a buffer holding `byte_count` bytes: a power of two, so
/// contents of varying length (text geometry) share a few buckets of the
/// free list, and at least one 4-byte word, since a copy moves whole words
/// and wgpu panics on a zero-sized slice.
pub fn padded_buffer_size(byte_count: usize) -> wgpu::BufferAddress {
    (byte_count as wgpu::BufferAddress)
        .max(wgpu::COPY_BUFFER_ALIGNMENT)
        .next_power_of_two()
}

/// How many pulls an entry nobody reads, or a free allocation nobody takes,
/// survives.
// TODO(Runtime) A provisional bound, replaced (not extended) by a measured
// VRAM budget with LRU eviction and pinning: without any bound, every size
// a graph was ever rendered at would stay in memory.
const LIFETIME_IN_PULLS: u64 = 120;

/// The runtime's one memory manager, shared by every simulation and by the
/// threads that instantiate them: the published op outputs by key, the free
/// lists of textures and buffers, and the pipelines the blit and the mipmap
/// generation build per format. Cheap to clone. The entries and the free
/// lists have a lock each, held for a lookup, an insert or a sweep: an
/// allocation or a pipeline is created outside them, after a miss, and a
/// pooled allocation released while the entries are locked returns to its
/// free list under the other lock. See `219-Cache Store.md`.
#[derive(Clone, Default, Derivative)]
#[derivative(Debug)]
pub struct CacheStore {
    #[derivative(Debug = "ignore")]
    shared: Arc<Mutex<Shared>>,
    #[derivative(Debug = "ignore")]
    free_lists: Arc<Mutex<FreeLists>>,
}

#[derive(Default)]
struct Shared {
    entries: HashMap<Key, Entry>,
    /// The pull the runtime is in: what an entry is stamped with when it is
    /// published or read.
    current_pull: PullId,
    blitters: HashMap<wgpu::TextureFormat, Arc<TextureBlitter>>,
    mipmap_pipelines: HashMap<wgpu::TextureFormat, Arc<MipmapPipeline>>,
}

struct Entry {
    outputs: Arc<KeyedOutputs>,
    last_used: PullId,
}

#[derive(Default)]
struct FreeLists {
    textures: HashMap<TextureSpec, Vec<(wgpu::Texture, PullId)>>,
    buffers: HashMap<BufferSpec, Vec<(wgpu::Buffer, PullId)>>,
    current_pull: PullId,
    /// Moves when the store is cleared: an allocation lent before is
    /// dropped when released rather than returned - after a device loss it
    /// belongs to the lost device.
    generation: u64,
}

impl CacheStore {
    /// The same entries and pipelines, with free lists of its own: for a
    /// thread whose frames are submitted apart from the pulls'. An
    /// allocation released by one encoder may still be read by a command it
    /// recorded, which only the queue's order keeps safe, and that order
    /// holds between frames submitted one after the other on one thread, not
    /// between two threads' encoders.
    pub fn with_free_lists_of_its_own(&self) -> Self {
        Self {
            shared: self.shared.clone(),
            free_lists: Arc::default(),
        }
    }

    /// The published outputs under `key`, marked as used this pull.
    pub fn get(&self, key: Key) -> Option<Arc<KeyedOutputs>> {
        let mut shared = lock(&self.shared);
        let pull = shared.current_pull;
        let entry = shared.entries.get_mut(&key)?;
        entry.last_used = pull;
        Some(entry.outputs.clone())
    }

    /// Marks the outputs under `key` as used this pull, if they are
    /// published: what keeps a live simulation's entries from the sweep.
    pub fn touch(&self, key: Key) {
        let mut shared = lock(&self.shared);
        let pull = shared.current_pull;
        if let Some(entry) = shared.entries.get_mut(&key) {
            entry.last_used = pull;
        }
    }

    /// Keeps `outputs` for whoever asks for their key next, this pull or a
    /// later one, in this simulation or another.
    pub fn publish(&self, outputs: Arc<KeyedOutputs>) {
        let replaced = {
            let mut shared = lock(&self.shared);
            let last_used = shared.current_pull;
            shared
                .entries
                .insert(outputs.key, Entry { outputs, last_used })
        };
        drop(replaced);
    }

    pub fn begin_pull(&self, pull: PullId) {
        lock(&self.shared).current_pull = pull;
        lock(&self.free_lists).current_pull = pull;
    }

    /// Drops the entries nobody read, and the free allocations nobody took,
    /// for `LIFETIME_IN_PULLS`; whoever still holds an entry's outputs keeps
    /// them.
    pub fn sweep(&self) {
        let swept: Vec<Entry> = {
            let mut shared = lock(&self.shared);
            let PullId(current) = shared.current_pull;
            let old: Vec<Key> = shared
                .entries
                .iter()
                .filter(|(_, entry)| entry.last_used.0 + LIFETIME_IN_PULLS < current)
                .map(|(key, _)| *key)
                .collect();
            old.iter()
                .filter_map(|key| shared.entries.remove(key))
                .collect()
        };
        drop(swept);
        let mut free_lists = lock(&self.free_lists);
        let PullId(current) = free_lists.current_pull;
        let is_recent = |released: PullId| released.0 + LIFETIME_IN_PULLS >= current;
        for list in free_lists.textures.values_mut() {
            list.retain(|(_, released)| is_recent(*released));
        }
        for list in free_lists.buffers.values_mut() {
            list.retain(|(_, released)| is_recent(*released));
        }
    }

    /// A texture of `spec`, from the free list or new. Its contents are
    /// whatever its last user left: treat them as garbage.
    pub fn acquire_texture(&self, device: &wgpu::Device, spec: &TextureSpec) -> PooledTexture {
        let (free, generation) = self.take_free(|lists| &mut lists.textures, spec);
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
        PooledTexture(Arc::new(self.lend(texture, *spec, generation)))
    }

    /// A buffer of `spec`, from the free list or new. Its contents are
    /// whatever its last user left. Unlabelled: a pooled buffer serves one
    /// op after another.
    pub fn acquire_buffer(&self, device: &wgpu::Device, spec: &BufferSpec) -> PooledBuffer {
        let (free, generation) = self.take_free(|lists| &mut lists.buffers, spec);
        let buffer = free.unwrap_or_else(|| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("PooledBuffer"),
                size: spec.size,
                usage: spec.usage,
                mapped_at_creation: false,
            })
        });
        PooledBuffer(Arc::new(self.lend(buffer, *spec, generation)))
    }

    fn take_free<Spec: Hash + Eq, Allocation>(
        &self,
        list: impl FnOnce(&mut FreeLists) -> &mut HashMap<Spec, Vec<(Allocation, PullId)>>,
        spec: &Spec,
    ) -> (Option<Allocation>, u64) {
        let mut free_lists = lock(&self.free_lists);
        let generation = free_lists.generation;
        let free = list(&mut free_lists)
            .get_mut(spec)
            .and_then(Vec::pop)
            .map(|(allocation, _)| allocation);
        (free, generation)
    }

    fn lend<Allocation: PooledAllocation>(
        &self,
        allocation: Allocation,
        spec: Allocation::Spec,
        generation: u64,
    ) -> Pooled<Allocation> {
        Pooled {
            allocation,
            spec,
            generation,
            free_lists: Arc::downgrade(&self.free_lists),
        }
    }

    /// The blitter writing to `format`: compiling its shader and pipeline is
    /// expensive, so it is built once per format.
    pub fn blitter(
        &self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Arc<TextureBlitter> {
        self.per_format(
            |shared| &mut shared.blitters,
            format,
            || TextureBlitter::new(device, format),
        )
    }

    /// The pipeline generating `format`'s mipmaps, built once per format.
    pub fn mipmap_pipeline(
        &self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Arc<MipmapPipeline> {
        self.per_format(
            |shared| &mut shared.mipmap_pipelines,
            format,
            || MipmapPipeline::new(device, format),
        )
    }

    /// The `format` entry of `map`, built by `build` outside the lock on a
    /// miss.
    fn per_format<Value>(
        &self,
        map: impl Fn(&mut Shared) -> &mut HashMap<wgpu::TextureFormat, Arc<Value>>,
        format: wgpu::TextureFormat,
        build: impl FnOnce() -> Value,
    ) -> Arc<Value> {
        if let Some(value) = map(&mut lock(&self.shared)).get(&format) {
            return value.clone();
        }
        let value = Arc::new(build());
        map(&mut lock(&self.shared))
            .entry(format)
            .or_insert(value)
            .clone()
    }

    /// Drops everything the store holds - after a device loss, all of it
    /// belongs to the lost device. Allocations still held elsewhere live on,
    /// and are dropped rather than returned when they are released.
    pub fn clear(&self) {
        let cleared = {
            let mut shared = lock(&self.shared);
            let current_pull = shared.current_pull;
            std::mem::replace(
                &mut *shared,
                Shared {
                    current_pull,
                    ..Shared::default()
                },
            )
        };
        drop(cleared);
        let mut free_lists = lock(&self.free_lists);
        debug!(
            "Clearing the cache store ({} free textures)",
            free_lists.textures.values().map(Vec::len).sum::<usize>()
        );
        free_lists.textures.clear();
        free_lists.buffers.clear();
        free_lists.generation += 1;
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
    /// The free lists' generation when it was lent.
    generation: u64,
    #[derivative(Debug = "ignore")]
    free_lists: Weak<Mutex<FreeLists>>,
}

trait PooledAllocation: Clone + std::fmt::Debug {
    type Spec: Copy + std::fmt::Debug;
    fn free_list(lists: &mut FreeLists, spec: Self::Spec) -> &mut Vec<(Self, PullId)>;
}

impl PooledAllocation for wgpu::Texture {
    type Spec = TextureSpec;
    fn free_list(lists: &mut FreeLists, spec: TextureSpec) -> &mut Vec<(Self, PullId)> {
        lists.textures.entry(spec).or_default()
    }
}

impl PooledAllocation for wgpu::Buffer {
    type Spec = BufferSpec;
    fn free_list(lists: &mut FreeLists, spec: BufferSpec) -> &mut Vec<(Self, PullId)> {
        lists.buffers.entry(spec).or_default()
    }
}

impl<Allocation: PooledAllocation> Drop for Pooled<Allocation> {
    fn drop(&mut self) {
        // Free lists gone, or cleared since: the allocation is simply dropped.
        let Some(free_lists) = self.free_lists.upgrade() else {
            return;
        };
        let mut free_lists = lock(&free_lists);
        if free_lists.generation != self.generation {
            return;
        }
        let released = free_lists.current_pull;
        Allocation::free_list(&mut free_lists, self.spec).push((self.allocation.clone(), released));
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

    fn spec() -> TextureSpec {
        TextureSpec {
            size: ImageSize::new(4, 4).unwrap(),
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            mip_level_count: 1,
        }
    }

    #[test]
    fn a_released_texture_is_the_next_acquire_of_its_spec() {
        let runtime = Runtime::new_headless().unwrap();
        let device = &runtime.gpu().device;
        let store = CacheStore::default();
        let first = store.acquire_texture(device, &spec());
        let held = store.acquire_texture(device, &spec());
        assert_ne!(*first, *held);
        let released = (*first).clone();
        drop(first);
        assert_eq!(*store.acquire_texture(device, &spec()), released);
    }

    /// After a device loss, what was lent before belongs to the lost device.
    #[test]
    fn a_texture_lent_before_a_clear_is_not_lent_again() {
        let runtime = Runtime::new_headless().unwrap();
        let device = &runtime.gpu().device;
        let store = CacheStore::default();
        let before = store.acquire_texture(device, &spec());
        let lost = (*before).clone();
        store.clear();
        drop(before);
        assert_ne!(*store.acquire_texture(device, &spec()), lost);
    }

    /// The sweep drops an entry whose outputs hold a pooled texture: the
    /// texture's release must not wait on a lock the sweep holds.
    #[test]
    fn sweeping_an_entry_holding_a_texture_returns_it() {
        let runtime = Runtime::new_headless().unwrap();
        let device = &runtime.gpu().device;
        let store = CacheStore::default();
        let texture = store.acquire_texture(device, &spec());
        let lent = (*texture).clone();
        store.publish(Arc::new(KeyedOutputs {
            key: Key::of(&1u64),
            outputs: vec![Data::Image(ImageData::from_gpu(texture, ColorSpace::Srgb))],
        }));
        store.begin_pull(PullId(LIFETIME_IN_PULLS + 1));
        store.sweep();
        assert_eq!(*store.acquire_texture(device, &spec()), lent);
    }
}
