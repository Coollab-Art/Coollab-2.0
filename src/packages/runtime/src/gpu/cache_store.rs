use crate::gpu::mipmap_pipeline::MipmapPipeline;
use crate::gpu::wgpu_context::OutOfGpuMemory;
use crate::gpu::texture_blitter::TextureBlitter;
use crate::prelude::*;
use derivative::Derivative;
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::hash::Hash;
use std::marker::PhantomData;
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

/// The runtime's one memory manager, shared by every simulation and by the
/// threads that instantiate them: the published op outputs by key, the free
/// lists of textures and buffers, and the memos - what is expensive to build
/// and shared by whoever needs the same one, a blit pipeline per format, an
/// FFT plan per length. Cheap to clone. What it holds is bounded by the
/// [`MemoryCaps`] the runtime measures (`trim`), the least recently used
/// first; what the current pull used is never dropped. The entries and the
/// free lists have a lock each, held for a lookup, an insert or a trim: an
/// allocation or a pipeline is created outside them, after a miss, and a
/// pooled allocation released while the entries are locked returns to its
/// free list under the other lock. What a frame publishes or releases
/// reaches other threads only once that frame is submitted ([`OpenFrame`]).
/// See `219-Cache Store.md`.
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
    /// What the entries hold in RAM.
    cpu_bytes: u64,
    /// The pull the runtime is in: what an entry is stamped with when it is
    /// published or read.
    current_pull: PullId,
    /// By the memo's type and key: two types may build one key. Never
    /// trimmed: a few pipelines and plans, bounded by the formats and
    /// lengths in use.
    memos: HashMap<(TypeId, Key), Arc<dyn Any + Send + Sync>>,
}

struct Entry {
    outputs: Arc<KeyedOutputs>,
    last_used: PullId,
    /// What its outputs hold in RAM, counted when it was published.
    cpu_bytes: u64,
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
    /// Of every allocation of this generation still alive - lent, in an
    /// entry, or free - estimated from its spec.
    allocated_bytes: u64,
}

/// What the store may hold, in bytes, measured by the runtime
/// (`gpu/memory_budget.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryCaps {
    pub vram: u64,
    pub ram: u64,
}

impl MemoryCaps {
    /// Nothing: what an out-of-memory error trims to.
    const NONE: Self = Self { vram: 0, ram: 0 };
}

impl CacheStore {
    /// The published outputs under `key`, marked as used this pull.
    pub fn get(&self, key: Key) -> Option<Arc<KeyedOutputs>> {
        let mut shared = lock(&self.shared);
        let pull = shared.current_pull;
        let entry = shared.entries.get_mut(&key)?;
        entry.last_used = pull;
        Some(entry.outputs.clone())
    }

    /// Keeps `outputs` for whoever asks for their key next, in this
    /// simulation or another, unless outputs of that key are already kept:
    /// those may be read by a frame not submitted yet, and the same key
    /// means the same content. Called once the commands that wrote them are
    /// submitted (`FrameEncoder::publish_on_submit`).
    pub(crate) fn publish(&self, outputs: Arc<KeyedOutputs>) {
        let mut shared = lock(&self.shared);
        if shared.entries.contains_key(&outputs.key) {
            return;
        }
        let cpu_bytes = outputs.outputs.iter().map(Data::cpu_bytes).sum();
        let entry = Entry {
            outputs,
            last_used: shared.current_pull,
            cpu_bytes,
        };
        shared.cpu_bytes += cpu_bytes;
        shared.entries.insert(entry.outputs.key, entry);
    }

    /// What the store's allocations take on the GPU, and its entries in RAM:
    /// what the runtime measures its caps against.
    pub fn bytes_in_use(&self) -> MemoryCaps {
        // One lock at a time: `trim` takes them in the other order.
        let vram = lock(&self.free_lists).allocated_bytes;
        let ram = lock(&self.shared).cpu_bytes;
        MemoryCaps { vram, ram }
    }

    pub fn begin_pull(&self, pull: PullId) {
        lock(&self.shared).current_pull = pull;
        lock(&self.free_lists).current_pull = pull;
    }

    /// Drops what it holds beyond `caps`: the free allocations first, the
    /// oldest released first, then the entries the least recently used
    /// first, and never one the current pull used. Whoever still holds an
    /// entry's outputs keeps them, and their memory still counts.
    pub fn trim(&self, caps: MemoryCaps) {
        let over_vram = || lock(&self.free_lists).allocated_bytes > caps.vram;
        let over_ram = |shared: &Shared| shared.cpu_bytes > caps.ram;
        self.drop_free_allocations_beyond(caps.vram);
        let is_over_vram = over_vram();
        let candidates: Vec<(PullId, Key)> = {
            let shared = lock(&self.shared);
            if !is_over_vram && !over_ram(&shared) {
                return;
            }
            let mut candidates: Vec<(PullId, Key)> = shared
                .entries
                .iter()
                .filter(|(_, entry)| entry.last_used != shared.current_pull)
                .map(|(key, entry)| (entry.last_used, *key))
                .collect();
            candidates.sort_by_key(|(last_used, _)| last_used.0);
            candidates
        };
        for (_, key) in candidates {
            let is_over_vram = over_vram();
            let removed = {
                let mut shared = lock(&self.shared);
                let is_over_ram = over_ram(&shared);
                if !is_over_vram && !is_over_ram {
                    return;
                }
                let helps = shared.entries.get(&key).is_some_and(|entry| {
                    (is_over_vram && entry.outputs.outputs.iter().any(Data::holds_gpu_objects))
                        || (is_over_ram && entry.cpu_bytes > 0)
                });
                if !helps {
                    continue;
                }
                let removed = shared.entries.remove(&key);
                if let Some(entry) = &removed {
                    shared.cpu_bytes -= entry.cpu_bytes;
                }
                removed
            };
            // Outside the lock: the last holder of an allocation returns it
            // to the free lists, which the next line drops.
            drop(removed);
            self.drop_free_allocations_beyond(caps.vram);
        }
    }

    /// Drops free allocations, the oldest released first, while the
    /// allocations take more than `vram`.
    fn drop_free_allocations_beyond(&self, vram: u64) {
        let dropped = {
            let mut free_lists = lock(&self.free_lists);
            if free_lists.allocated_bytes <= vram {
                return;
            }
            let lists = &mut *free_lists;
            let mut free: Vec<(PullId, Free)> = lists
                .textures
                .iter()
                .flat_map(|(spec, list)| {
                    list.iter()
                        .enumerate()
                        .map(|(index, (_, released))| (*released, Free::Texture(*spec, index)))
                })
                .chain(lists.buffers.iter().flat_map(|(spec, list)| {
                    list.iter()
                        .enumerate()
                        .map(|(index, (_, released))| (*released, Free::Buffer(*spec, index)))
                }))
                .collect();
            free.sort_by_key(|(released, _)| released.0);
            let mut to_drop = Vec::new();
            for (_, free) in free {
                if lists.allocated_bytes <= vram {
                    break;
                }
                let bytes = match free {
                    Free::Texture(spec, _) => texture_bytes(&spec),
                    Free::Buffer(spec, _) => spec.size,
                };
                lists.allocated_bytes = lists.allocated_bytes.saturating_sub(bytes);
                to_drop.push(free);
            }
            // Highest index first, so a removal never moves one still to come.
            to_drop.sort_by_key(|free| std::cmp::Reverse(free.index()));
            to_drop
                .into_iter()
                .filter_map(|free| match free {
                    Free::Texture(spec, index) => lists
                        .textures
                        .get_mut(&spec)
                        .map(|list| FreeAllocation::Texture(list.remove(index).0)),
                    Free::Buffer(spec, index) => lists
                        .buffers
                        .get_mut(&spec)
                        .map(|list| FreeAllocation::Buffer(list.remove(index).0)),
                })
                .collect::<Vec<_>>()
        };
        debug!("Dropped {} free allocations over the budget", dropped.len());
    }

    /// A texture of `spec`, from the free list or new. Its contents are
    /// whatever its last user left: treat them as garbage.
    pub fn acquire_texture(&self, gpu: &GpuDevice, spec: &TextureSpec) -> Result<PooledTexture> {
        let (free, generation) = self.take_free::<wgpu::Texture>(spec);
        let texture = match free {
            Some(texture) => texture,
            None => self.create(gpu, texture_bytes(spec), "create a texture", || {
                debug!(
                    "Creating a texture ({}x{}, {:?})",
                    spec.size.width(),
                    spec.size.height(),
                    spec.format
                );
                gpu.device.create_texture(&wgpu::TextureDescriptor {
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
            })?,
        };
        Ok(PooledTexture(Arc::new(self.lend(texture, *spec, generation))))
    }

    /// A buffer of `spec`, from the free list or new. Its contents are
    /// whatever its last user left. Unlabelled: a pooled buffer serves one
    /// op after another.
    pub fn acquire_buffer(&self, gpu: &GpuDevice, spec: &BufferSpec) -> Result<PooledBuffer> {
        let (free, generation) = self.take_free::<wgpu::Buffer>(spec);
        let buffer = match free {
            Some(buffer) => buffer,
            None => self.create(gpu, spec.size, "create a buffer", || {
                gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("PooledBuffer"),
                    size: spec.size,
                    usage: spec.usage,
                    mapped_at_creation: false,
                })
            })?,
        };
        Ok(PooledBuffer(Arc::new(self.lend(buffer, *spec, generation))))
    }

    /// `create`'s allocation, counted. Out of memory - over the budget the
    /// OS gives us, which the instance asks wgpu to refuse before the device
    /// is lost (`new_instance`) - it drops everything the current pull does
    /// not use and tries once more.
    fn create<Allocation>(
        &self,
        gpu: &GpuDevice,
        bytes: u64,
        what: &str,
        create: impl Fn() -> Allocation,
    ) -> Result<Allocation> {
        let allocation = match gpu.catch_errors(what, &create) {
            Err(error) if error.find::<OutOfGpuMemory>().is_some() => {
                self.trim(MemoryCaps::NONE);
                gpu.catch_errors(what, &create)?
            }
            result => result?,
        };
        lock(&self.free_lists).allocated_bytes += bytes;
        Ok(allocation)
    }

    /// A free allocation of `spec`: first one this thread's open frame
    /// released (reusing it within the frame that last used it is ordered
    /// by the frame's encoder), then one of the shared free lists.
    fn take_free<Allocation: PooledAllocation>(
        &self,
        spec: &Allocation::Spec,
    ) -> (Option<Allocation>, u64) {
        let mut free_lists = lock(&self.free_lists);
        let generation = free_lists.generation;
        let released_by_this_frame = OPEN_FRAMES
            .try_with(|frames| {
                let mut frames = frames.borrow_mut();
                let list = Allocation::pending(frames.last_mut()?);
                let position = list.iter().position(|lent| {
                    lent.spec == *spec
                        && lent.generation == generation
                        && std::ptr::eq(lent.free_lists.as_ptr(), Arc::as_ptr(&self.free_lists))
                })?;
                Some(list.swap_remove(position).allocation)
            })
            .ok()
            .flatten();
        let free = released_by_this_frame.or_else(|| {
            Allocation::free_list(&mut free_lists, *spec)
                .pop()
                .map(|(allocation, _)| allocation)
        });
        (free, generation)
    }

    fn lend<Allocation: PooledAllocation>(
        &self,
        allocation: Allocation,
        spec: Allocation::Spec,
        generation: u64,
    ) -> Pooled<Allocation> {
        Pooled(Lent {
            allocation,
            spec,
            generation,
            free_lists: Arc::downgrade(&self.free_lists),
        })
    }

    /// The blitter writing to `format`: compiling its shader and pipeline is
    /// expensive, so it is built once per format.
    pub fn blitter(
        &self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Arc<TextureBlitter> {
        self.memo(Key::of(&format), || TextureBlitter::new(device, format))
    }

    /// The pipeline generating `format`'s mipmaps, built once per format.
    pub fn mipmap_pipeline(
        &self,
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
    ) -> Arc<MipmapPipeline> {
        self.memo(Key::of(&format), || MipmapPipeline::new(device, format))
    }

    /// The `Value` under `key`, built by `build` on a miss - outside the
    /// lock, so a slow build never blocks another thread's frame. `key` says
    /// everything the value is built from; a caller building the same kind
    /// of memo from several places goes through one function building both
    /// (`blitter`), so they cannot disagree.
    pub fn memo<Value: Send + Sync + 'static>(
        &self,
        key: Key,
        build: impl FnOnce() -> Value,
    ) -> Arc<Value> {
        let key = (TypeId::of::<Value>(), key);
        let found = lock(&self.shared).memos.get(&key).cloned();
        let value = found.unwrap_or_else(|| {
            let built: Arc<dyn Any + Send + Sync> = Arc::new(build());
            lock(&self.shared)
                .memos
                .entry(key)
                .or_insert(built)
                .clone()
        });
        #[expect(clippy::unwrap_used, reason = "stored under its own type's id")]
        let value = value.downcast::<Value>().ok().unwrap();
        value
    }

    /// Drops everything the store holds: for a benchmark, which measures
    /// cold caches (`72-Benchmark Cache Reset.md`). Allocations still held
    /// elsewhere live on, and are dropped rather than returned when they are
    /// released.
    pub fn clear(&self) {
        self.drop_entries(|_| true);
    }

    /// Drops what belongs to a lost device: the entries holding a GPU
    /// object, the memos (a pipeline, mostly) and the free allocations. What
    /// lives on the CPU - a decoded image, a file's bytes, a parsed font - is
    /// still good.
    pub fn forget_device(&self) {
        self.drop_entries(|entry| entry.outputs.outputs.iter().any(Data::holds_gpu_objects));
    }

    fn drop_entries(&self, drops: impl Fn(&Entry) -> bool) {
        let dropped = {
            let mut shared = lock(&self.shared);
            let (dropped, kept): (HashMap<Key, Entry>, HashMap<Key, Entry>) =
                std::mem::take(&mut shared.entries)
                    .into_iter()
                    .partition(|(_, entry)| drops(entry));
            shared.cpu_bytes = kept.values().map(|entry| entry.cpu_bytes).sum();
            shared.entries = kept;
            (dropped, std::mem::take(&mut shared.memos))
        };
        drop(dropped);
        let mut free_lists = lock(&self.free_lists);
        debug!(
            "Clearing the cache store ({} free textures)",
            free_lists.textures.values().map(Vec::len).sum::<usize>()
        );
        free_lists.textures.clear();
        free_lists.buffers.clear();
        free_lists.generation += 1;
        free_lists.allocated_bytes = 0;
    }
}

/// A free allocation, by its place in the free lists.
#[derive(Clone, Copy)]
enum Free {
    Texture(TextureSpec, usize),
    Buffer(BufferSpec, usize),
}

impl Free {
    fn index(self) -> usize {
        match self {
            Free::Texture(_, index) | Free::Buffer(_, index) => index,
        }
    }
}

/// A free allocation taken out of the free lists, to drop.
enum FreeAllocation {
    Texture(#[expect(dead_code, reason = "held to be dropped outside the lock")] wgpu::Texture),
    Buffer(#[expect(dead_code, reason = "held to be dropped outside the lock")] wgpu::Buffer),
}

/// What a texture of `spec` takes on the GPU, every mip level included: an
/// estimate, which the driver's padding and alignment exceed a little.
fn texture_bytes(spec: &TextureSpec) -> u64 {
    // A depth-stencil format has no single block size: 4 bytes a texel is
    // what they take at most, but for the 64-bit `Depth32FloatStencil8`.
    let bytes_per_texel = u64::from(spec.format.block_copy_size(None).unwrap_or(4));
    (0..spec.mip_level_count)
        .map(|level| {
            let width = u64::from((spec.size.width() >> level).max(1));
            let height = u64::from((spec.size.height() >> level).max(1));
            width * height * bytes_per_texel
        })
        .sum()
}

/// An allocation lent by the [`CacheStore`]: back on its free list when the
/// last clone drops. Holding a clone is what keeps it out of reuse - the
/// lease any holder outside the executor needs (the preview's image, a
/// frame-history ring, a readback in flight).
#[derive(Debug)]
struct Pooled<Allocation: PooledAllocation>(Lent<Allocation>);

/// A lent allocation, with what it returns to.
#[derive(Derivative)]
#[derivative(Debug)]
struct Lent<Allocation: PooledAllocation> {
    allocation: Allocation,
    spec: Allocation::Spec,
    /// The free lists' generation when it was lent.
    generation: u64,
    #[derivative(Debug = "ignore")]
    free_lists: Weak<Mutex<FreeLists>>,
}

impl<Allocation: PooledAllocation> Lent<Allocation> {
    fn return_to_free_list(self) {
        // Free lists gone, or cleared since: the allocation is simply dropped.
        let Some(free_lists) = self.free_lists.upgrade() else {
            return;
        };
        let mut free_lists = lock(&free_lists);
        if free_lists.generation != self.generation {
            return;
        }
        let released = free_lists.current_pull;
        Allocation::free_list(&mut free_lists, self.spec).push((self.allocation, released));
    }
}

trait PooledAllocation: Clone + std::fmt::Debug {
    type Spec: Copy + std::fmt::Debug + Hash + Eq;
    fn free_list(lists: &mut FreeLists, spec: Self::Spec) -> &mut Vec<(Self, PullId)>;
    fn pending(releases: &mut Releases) -> &mut Vec<Lent<Self>>;
}

impl PooledAllocation for wgpu::Texture {
    type Spec = TextureSpec;
    fn free_list(lists: &mut FreeLists, spec: TextureSpec) -> &mut Vec<(Self, PullId)> {
        lists.textures.entry(spec).or_default()
    }
    fn pending(releases: &mut Releases) -> &mut Vec<Lent<Self>> {
        &mut releases.textures
    }
}

impl PooledAllocation for wgpu::Buffer {
    type Spec = BufferSpec;
    fn free_list(lists: &mut FreeLists, spec: BufferSpec) -> &mut Vec<(Self, PullId)> {
        lists.buffers.entry(spec).or_default()
    }
    fn pending(releases: &mut Releases) -> &mut Vec<Lent<Self>> {
        &mut releases.buffers
    }
}

impl<Allocation: PooledAllocation> Drop for Pooled<Allocation> {
    fn drop(&mut self) {
        let lent = Lent {
            allocation: self.0.allocation.clone(),
            spec: self.0.spec,
            generation: self.0.generation,
            free_lists: self.0.free_lists.clone(),
        };
        // Held by this thread's open frame, which may have recorded a
        // command using it; returned at once when no frame is open, or when
        // the thread is shutting down.
        let not_held = OPEN_FRAMES
            .try_with(|frames| match frames.borrow_mut().last_mut() {
                Some(frame) => {
                    Allocation::pending(frame).push(lent);
                    None
                }
                None => Some(lent),
            })
            .unwrap_or(None);
        if let Some(lent) = not_held {
            lent.return_to_free_list();
        }
    }
}

thread_local! {
    /// What each frame open on this thread released, innermost last.
    static OPEN_FRAMES: RefCell<Vec<Releases>> = const { RefCell::new(Vec::new()) };
}

/// The allocations a frame released.
#[derive(Default)]
struct Releases {
    textures: Vec<Lent<wgpu::Texture>>,
    buffers: Vec<Lent<wgpu::Buffer>>,
}

impl Releases {
    fn return_to_free_lists(self) {
        self.textures
            .into_iter()
            .for_each(Lent::return_to_free_list);
        self.buffers.into_iter().for_each(Lent::return_to_free_list);
    }
}

/// A frame open on this thread: an allocation released while it is open
/// stays out of the shared free lists until the frame is submitted. A
/// command the frame recorded may still read it, and another thread's frame
/// writing it, submitted first, would run before that read: the queue only
/// orders submits. The frame itself reuses it at once, since its encoder
/// orders its own commands. Not `Send`: the releases it holds are this
/// thread's.
pub(crate) struct OpenFrame {
    /// Its place among the frames open on this thread.
    depth: usize,
    not_send: PhantomData<*const ()>,
}

impl OpenFrame {
    pub fn open() -> Self {
        let depth = OPEN_FRAMES.with_borrow_mut(|frames| {
            frames.push(Releases::default());
            frames.len() - 1
        });
        Self {
            depth,
            not_send: PhantomData,
        }
    }

    /// The frame was submitted: what it released goes to other threads,
    /// through the frame it is nested in if any, whose own commands may
    /// still read it.
    pub fn submitted(&self) {
        let released = OPEN_FRAMES.with_borrow_mut(|frames| {
            let released = std::mem::take(&mut frames[self.depth]);
            match self.depth.checked_sub(1) {
                Some(outer) => {
                    let outer = &mut frames[outer];
                    outer.textures.extend(released.textures);
                    outer.buffers.extend(released.buffers);
                    None
                }
                None => Some(released),
            }
        });
        // Outside the borrow: a return locks the free lists.
        if let Some(released) = released {
            released.return_to_free_lists();
        }
    }
}

impl Drop for OpenFrame {
    /// What was recorded and not submitted never runs, so what the frame
    /// released is free either way.
    fn drop(&mut self) {
        self.submitted();
        let _closed = OPEN_FRAMES.try_with(|frames| frames.borrow_mut().pop());
    }
}

/// A texture lent by the [`CacheStore`]. Cheap to clone.
#[derive(Clone, Debug)]
pub struct PooledTexture(Arc<Pooled<wgpu::Texture>>);

impl std::ops::Deref for PooledTexture {
    type Target = wgpu::Texture;
    fn deref(&self) -> &wgpu::Texture {
        &self.0.0.allocation
    }
}

/// A buffer lent by the [`CacheStore`]. Cheap to clone.
#[derive(Clone, Debug)]
pub struct PooledBuffer(Arc<Pooled<wgpu::Buffer>>);

impl std::ops::Deref for PooledBuffer {
    type Target = wgpu::Buffer;
    fn deref(&self) -> &wgpu::Buffer {
        &self.0.0.allocation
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
        let gpu = runtime.gpu();
        let store = CacheStore::default();
        let first = store.acquire_texture(gpu, &spec()).unwrap();
        let held = store.acquire_texture(gpu, &spec()).unwrap();
        assert_ne!(*first, *held);
        let released = (*first).clone();
        drop(first);
        assert_eq!(*store.acquire_texture(gpu, &spec()).unwrap(), released);
    }

    /// Another thread's frame, submitted first, would write it before the
    /// open frame's commands read it; the open frame itself may reuse it.
    #[test]
    fn a_texture_released_in_an_open_frame_is_kept_from_other_threads_until_it_is_submitted() {
        let runtime = Runtime::new_headless().unwrap();
        let gpu = runtime.gpu().clone();
        let store = CacheStore::default();
        let frame = OpenFrame::open();
        let texture = store.acquire_texture(&gpu, &spec()).unwrap();
        let released = (*texture).clone();
        drop(texture);
        let other_thread = {
            let (store, gpu) = (store.clone(), gpu.clone());
            move || (*store.acquire_texture(&gpu, &spec()).unwrap()).clone()
        };
        assert_ne!(
            std::thread::spawn(other_thread.clone()).join().unwrap(),
            released
        );
        let reacquired = store.acquire_texture(&gpu, &spec()).unwrap();
        assert_eq!(*reacquired, released);
        drop(reacquired);
        frame.submitted();
        assert_eq!(std::thread::spawn(other_thread).join().unwrap(), released);
    }

    /// A key is built once per type: another type under the same key is
    /// another memo.
    #[test]
    fn a_memo_is_built_once_per_type_and_key() {
        let store = CacheStore::default();
        let key = Key::of(&1u64);
        let first = store.memo(key, || 1u32);
        assert!(Arc::ptr_eq(&first, &store.memo(key, || 2u32)));
        assert_eq!(*store.memo(key, || 3u64), 3);
    }

    /// Publishes, under `key`, an image holding a texture of its own.
    fn publish_texture(store: &CacheStore, gpu: &GpuDevice, key: u64) -> Key {
        let key = Key::of(&key);
        let texture = store.acquire_texture(gpu, &spec()).unwrap();
        store.publish(Arc::new(KeyedOutputs {
            key,
            outputs: vec![Data::Image(ImageData::from_gpu(
                key,
                texture,
                ColorSpace::Srgb,
            ))],
        }));
        key
    }

    /// A decoded image, a file's bytes: what lives on the CPU survives the
    /// device.
    #[test]
    fn a_lost_device_takes_the_entries_holding_gpu_objects_only() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        let on_cpu = Key::of(&1u64);
        store.publish(Arc::new(KeyedOutputs {
            key: on_cpu,
            outputs: vec![Data::Bytes(BytesData(Arc::new(vec![1, 2, 3])))],
        }));
        let on_gpu = publish_texture(&store, runtime.gpu(), 2);
        store.forget_device();
        assert!(store.get(on_cpu).is_some());
        assert!(store.get(on_gpu).is_none());
    }

    /// After a device loss, what was lent before belongs to the lost device.
    #[test]
    fn a_texture_lent_before_a_clear_is_not_lent_again() {
        let runtime = Runtime::new_headless().unwrap();
        let gpu = runtime.gpu();
        let store = CacheStore::default();
        let before = store.acquire_texture(gpu, &spec()).unwrap();
        let lost = (*before).clone();
        store.clear();
        drop(before);
        assert_ne!(*store.acquire_texture(gpu, &spec()).unwrap(), lost);
    }

    /// Over the cap, the free allocations go first, then the least recently
    /// used entries, and what the current pull used stays whatever the cap.
    #[test]
    fn trimming_drops_the_least_recently_used_and_never_what_this_pull_used() {
        let runtime = Runtime::new_headless().unwrap();
        let gpu = runtime.gpu();
        let store = CacheStore::default();
        let one_texture = texture_bytes(&spec());
        store.begin_pull(PullId(1));
        let old = publish_texture(&store, gpu, 1);
        store.begin_pull(PullId(2));
        let recent = publish_texture(&store, gpu, 2);
        store.begin_pull(PullId(3));
        let used_now = publish_texture(&store, gpu, 3);
        // Free once released, last: an acquire would take it again.
        drop(store.acquire_texture(gpu, &spec()).unwrap());
        assert_eq!(store.bytes_in_use().vram, 4 * one_texture);

        store.trim(MemoryCaps {
            vram: 2 * one_texture,
            ram: u64::MAX,
        });
        assert!(store.get(old).is_none());
        assert!(store.get(recent).is_some());
        assert_eq!(store.bytes_in_use().vram, 2 * one_texture);

        store.begin_pull(PullId(4));
        assert!(store.get(used_now).is_some());
        store.trim(MemoryCaps::NONE);
        assert!(store.get(recent).is_none());
        assert!(store.get(used_now).is_some());
        assert_eq!(store.bytes_in_use().vram, one_texture);
    }
}
