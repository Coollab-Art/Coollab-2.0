use crate::gpu::mipmap_pipeline::MipmapPipeline;
use crate::gpu::texture_blitter::TextureBlitter;
use crate::gpu::wgpu_context::OutOfGpuMemory;
use crate::prelude::*;
use derivative::Derivative;
use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::hash::Hash;
use std::marker::PhantomData;
use std::sync::{Mutex, Weak};
use tracing::{debug, trace};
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

/// How many pulls a free allocation nobody takes is kept: a couple of
/// seconds of an animated preview.
const FREE_LIFETIME_IN_PULLS: u64 = 120;

/// The runtime's one memory manager, shared by every simulation and by the
/// threads that instantiate them: the published op outputs by key, the free
/// lists of textures and buffers, and the memos - what is expensive to build
/// and shared by whoever needs the same one, a blit pipeline per format, an
/// FFT plan per length. Cheap to clone. Bounded by the [`MemoryBytes`] the
/// runtime measures (`trim`); what a frame publishes or releases reaches
/// other threads only once it is submitted ([`OpenFrame`]). See
/// `219-Cache Store.md` and `220-Memory Budget.md`.
#[derive(Clone, Default, Derivative)]
#[derivative(Debug)]
pub struct CacheStore {
    // A lock each, held for a lookup, an insert or a trim: an allocation or a
    // pipeline is created outside them, after a miss, and an allocation
    // released while `published` is locked returns to `pool` under its own.
    #[derivative(Debug = "ignore")]
    published: Arc<Mutex<Published>>,
    #[derivative(Debug = "ignore")]
    pool: Arc<Mutex<Pool>>,
}

#[derive(Default)]
struct Published {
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
    /// The uploads asked for, and in which pull: one asked for in a single
    /// pull is not worth keeping (`was_uploaded_before`).
    uploads_asked_for: HashMap<Key, PullId>,
}

struct Entry {
    outputs: Arc<KeyedOutputs>,
    last_used: PullId,
    /// What its outputs hold in RAM, counted when it was published.
    cpu_bytes: u64,
}

/// Every texture and buffer the store made: how much they take, and the
/// free ones, by spec, the oldest released first.
#[derive(Default)]
struct Pool {
    free_textures: HashMap<TextureSpec, Vec<(wgpu::Texture, PullId)>>,
    free_buffers: HashMap<BufferSpec, Vec<(wgpu::Buffer, PullId)>>,
    current_pull: PullId,
    /// Moves when the store is cleared: an allocation lent before is
    /// dropped when released rather than returned - after a device loss it
    /// belongs to the lost device.
    generation: u64,
    /// Of every allocation of this generation still alive - lent, in an
    /// entry, or free - estimated from its spec.
    allocated_bytes: u64,
}

/// Bytes on the GPU and in RAM: what the store may hold, or what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryBytes {
    pub vram: u64,
    pub ram: u64,
}

impl MemoryBytes {
    /// What an out-of-memory error trims to.
    const ZERO: Self = Self { vram: 0, ram: 0 };
}

impl CacheStore {
    /// The published outputs under `key`, marked as used this pull.
    pub fn get(&self, key: Key) -> Option<Arc<KeyedOutputs>> {
        let mut published = lock(&self.published);
        let pull = published.current_pull;
        let entry = published.entries.get_mut(&key)?;
        entry.last_used = pull;
        Some(entry.outputs.clone())
    }

    /// Marks the outputs under `key` as used this pull, if they are
    /// published: what keeps a live simulation's entries from a trim.
    pub fn touch(&self, key: Key) {
        let mut published = lock(&self.published);
        let pull = published.current_pull;
        if let Some(entry) = published.entries.get_mut(&key) {
            entry.last_used = pull;
        }
    }

    /// Keeps `outputs` for whoever asks for their key next, in this
    /// simulation or another, unless outputs of that key are already kept:
    /// those may be read by a frame not submitted yet, and the same key
    /// means the same content. Called once the commands that wrote them are
    /// submitted (`FrameEncoder::publish_on_submit`).
    pub(crate) fn publish(&self, outputs: Arc<KeyedOutputs>) {
        let mut published = lock(&self.published);
        if published.entries.contains_key(&outputs.key) {
            return;
        }
        let cpu_bytes = outputs.outputs.iter().map(Data::cpu_bytes).sum();
        let entry = Entry {
            outputs,
            last_used: published.current_pull,
            cpu_bytes,
        };
        published.cpu_bytes += cpu_bytes;
        published.entries.insert(entry.outputs.key, entry);
    }

    /// Whether the upload under `key` was asked for in an earlier pull, and
    /// marks it as asked for in this one: an image whose key changes every
    /// frame is uploaded once and never again, so its upload is not worth
    /// keeping - the rule an op's output is published by (`219-Cache Store.md`).
    pub(crate) fn was_uploaded_before(&self, key: Key) -> bool {
        let mut published = lock(&self.published);
        let pull = published.current_pull;
        published
            .uploads_asked_for
            .insert(key, pull)
            .is_some_and(|asked_in| asked_in != pull)
    }

    /// What the store's allocations take on the GPU, and its entries in RAM:
    /// what the runtime measures its caps against.
    pub fn bytes_in_use(&self) -> MemoryBytes {
        // One lock at a time: `trim` takes them in the other order.
        let vram = lock(&self.pool).allocated_bytes;
        let ram = lock(&self.published).cpu_bytes;
        MemoryBytes { vram, ram }
    }

    pub fn begin_pull(&self, pull: PullId) {
        lock(&self.published).current_pull = pull;
        lock(&self.pool).current_pull = pull;
    }

    /// Drops what it holds beyond `caps`: the free allocations first, the
    /// oldest released first, then the entries the least recently used
    /// first, and never one the current pull used. Whoever still holds an
    /// entry's outputs keeps them, and their memory still counts. A free
    /// allocation nobody took for `FREE_LIFETIME_IN_PULLS` goes whatever the
    /// caps: it holds no content, and the size it was made for may never
    /// come back (a resized window).
    pub fn trim(&self, caps: MemoryBytes) {
        {
            // An upload asked for before the last pull is not asked for again.
            let mut published = lock(&self.published);
            let current = published.current_pull.0;
            published
                .uploads_asked_for
                .retain(|_, asked_in| asked_in.0 + 1 >= current);
        }
        self.drop_free_allocations_beyond(caps.vram);
        // An entry the current pull did not use is read by no command this
        // thread's open frame recorded: what it holds is free at once.
        let _suspended = SuspendedFrames::begin();
        for key in self.eviction_candidates() {
            let is_over_vram = lock(&self.pool).allocated_bytes > caps.vram;
            let evicted = {
                let mut published = lock(&self.published);
                let is_over_ram = published.cpu_bytes > caps.ram;
                if !is_over_vram && !is_over_ram {
                    return;
                }
                let frees_what_is_over = published.entries.get(&key).is_some_and(|entry| {
                    (is_over_vram && entry.outputs.outputs.iter().any(Data::holds_gpu_objects))
                        || (is_over_ram && entry.cpu_bytes > 0)
                });
                if !frees_what_is_over {
                    continue;
                }
                let evicted = published.entries.remove(&key);
                if let Some(entry) = &evicted {
                    published.cpu_bytes -= entry.cpu_bytes;
                }
                evicted
            };
            // Outside the lock: the last holder of an allocation returns it
            // to the pool, which the next line drops.
            drop(evicted);
            self.drop_free_allocations_beyond(caps.vram);
        }
    }

    /// The entries the current pull did not use, the least recently used
    /// first.
    fn eviction_candidates(&self) -> Vec<Key> {
        let published = lock(&self.published);
        let mut candidates: Vec<(PullId, Key)> = published
            .entries
            .iter()
            .filter(|(_, entry)| entry.last_used != published.current_pull)
            .map(|(key, entry)| (entry.last_used, *key))
            .collect();
        candidates.sort_by_key(|(last_used, _)| last_used.0);
        candidates.into_iter().map(|(_, key)| key).collect()
    }

    /// Drops free allocations, the oldest released first, while the
    /// allocations take more than `vram`, and those released more than
    /// `FREE_LIFETIME_IN_PULLS` ago.
    fn drop_free_allocations_beyond(&self, vram: u64) {
        let mut dropped = (Vec::new(), Vec::new());
        {
            let mut pool = lock(&self.pool);
            let pool = &mut *pool;
            let PullId(current) = pool.current_pull;
            enum Oldest {
                Texture(TextureSpec),
                Buffer(BufferSpec),
            }
            loop {
                // Each list is in release order: its oldest is its first.
                let (released, oldest) = match (
                    oldest_free(&pool.free_textures),
                    oldest_free(&pool.free_buffers),
                ) {
                    (Some(texture), Some(buffer)) if buffer.0.0 < texture.0.0 => {
                        (buffer.0, Oldest::Buffer(buffer.1))
                    }
                    (Some(texture), _) => (texture.0, Oldest::Texture(texture.1)),
                    (None, Some(buffer)) => (buffer.0, Oldest::Buffer(buffer.1)),
                    (None, None) => break,
                };
                let is_too_old = released.0 + FREE_LIFETIME_IN_PULLS < current;
                if pool.allocated_bytes <= vram && !is_too_old {
                    break;
                }
                let bytes = match oldest {
                    Oldest::Texture(spec) => {
                        take_oldest(&mut pool.free_textures, spec, &mut dropped.0);
                        texture_bytes(&spec)
                    }
                    Oldest::Buffer(spec) => {
                        take_oldest(&mut pool.free_buffers, spec, &mut dropped.1);
                        spec.size
                    }
                };
                pool.allocated_bytes = pool.allocated_bytes.saturating_sub(bytes);
            }
        }
        if !dropped.0.is_empty() || !dropped.1.is_empty() {
            trace!(
                "Dropped {} free textures and {} free buffers, over the budget or unused for a while",
                dropped.0.len(),
                dropped.1.len()
            );
        }
    }

    /// A texture of `spec`, from the free list or new. Its contents are
    /// whatever its last user left: treat them as garbage.
    pub fn acquire_texture(&self, gpu: &GpuDevice, spec: &TextureSpec) -> Result<PooledTexture> {
        let (free, generation) = self.take_free::<wgpu::Texture>(spec);
        let texture = match free {
            Some(texture) => texture,
            None => self.allocate_counted(gpu, texture_bytes(spec), "create a texture", || {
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
        Ok(PooledTexture(Arc::new(
            self.lend(texture, *spec, generation),
        )))
    }

    /// A buffer of `spec`, from the free list or new. Its contents are
    /// whatever its last user left. Unlabelled: a pooled buffer serves one
    /// op after another.
    pub fn acquire_buffer(&self, gpu: &GpuDevice, spec: &BufferSpec) -> Result<PooledBuffer> {
        let (free, generation) = self.take_free::<wgpu::Buffer>(spec);
        let buffer = match free {
            Some(buffer) => buffer,
            None => self.allocate_counted(gpu, spec.size, "create a buffer", || {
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

    /// Counts `bytes` against the budget for what `allocate` makes. Out of
    /// GPU memory, it trims to nothing and tries once more.
    fn allocate_counted<Allocation>(
        &self,
        gpu: &GpuDevice,
        bytes: u64,
        what_failed: &str,
        allocate: impl Fn() -> Allocation,
    ) -> Result<Allocation> {
        let allocation = match gpu.catch_errors(what_failed, &allocate) {
            Err(error) if error.find::<OutOfGpuMemory>().is_some() => {
                self.trim(MemoryBytes::ZERO);
                gpu.catch_errors(what_failed, &allocate)?
            }
            result => result?,
        };
        lock(&self.pool).allocated_bytes += bytes;
        Ok(allocation)
    }

    /// A free allocation of `spec`: first one this thread's open frame
    /// released (reusing it within the frame that last used it is ordered
    /// by the frame's encoder), then one of the pool's.
    fn take_free<Allocation: PooledAllocation>(
        &self,
        spec: &Allocation::Spec,
    ) -> (Option<Allocation>, u64) {
        let mut pool = lock(&self.pool);
        let generation = pool.generation;
        let released_by_this_frame = OPEN_FRAMES
            .try_with(|frames| {
                let mut frames = frames.borrow_mut();
                let list = Allocation::released_in(frames.last_mut()?);
                let position = list.iter().position(|lent| {
                    lent.spec == *spec
                        && lent.generation == generation
                        && std::ptr::eq(lent.pool.as_ptr(), Arc::as_ptr(&self.pool))
                })?;
                Some(list.swap_remove(position).allocation)
            })
            .ok()
            .flatten();
        let free = released_by_this_frame.or_else(|| {
            Allocation::free_list(&mut pool, *spec)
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
            pool: Arc::downgrade(&self.pool),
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

    /// The memo under `key`, built by `build` on a miss - outside the lock,
    /// so a slow build never blocks another thread's frame. `key` says
    /// everything it is built from. Callers of one memo type that build it
    /// in several places go through one typed accessor (`blitter`), so their
    /// keys cannot disagree.
    pub fn memo<Memo: Send + Sync + 'static>(
        &self,
        key: Key,
        build: impl FnOnce() -> Memo,
    ) -> Arc<Memo> {
        let key = (TypeId::of::<Memo>(), key);
        let found = lock(&self.published).memos.get(&key).cloned();
        let memo = found.unwrap_or_else(|| {
            let built: Arc<dyn Any + Send + Sync> = Arc::new(build());
            lock(&self.published)
                .memos
                .entry(key)
                .or_insert(built)
                .clone()
        });
        #[expect(clippy::unwrap_used, reason = "stored under its own type's id")]
        let memo = memo.downcast::<Memo>().ok().unwrap();
        memo
    }

    /// Drops everything the store holds: for a benchmark, which measures
    /// cold caches (`72-Benchmark Cache Reset.md`). Allocations still held
    /// elsewhere live on, and are dropped rather than returned when they are
    /// released.
    pub fn clear(&self) {
        self.reset(|_| false);
    }

    /// Drops what belongs to a lost device: the entries holding a GPU
    /// object, the memos (a pipeline, mostly; a plan is cheap to make again)
    /// and the free allocations. What lives on the CPU - a decoded image, a
    /// file's bytes, a parsed font - is still good.
    pub fn forget_device(&self) {
        self.reset(|entry| !entry.outputs.outputs.iter().any(Data::holds_gpu_objects));
    }

    /// Drops the memos, the free allocations and the entries `keep_entry`
    /// refuses, and moves the generation on: what is lent now is dropped
    /// when released.
    fn reset(&self, keep_entry: impl Fn(&Entry) -> bool) {
        let dropped = {
            let mut published = lock(&self.published);
            let (kept, dropped): (HashMap<Key, Entry>, HashMap<Key, Entry>) =
                std::mem::take(&mut published.entries)
                    .into_iter()
                    .partition(|(_, entry)| keep_entry(entry));
            published.cpu_bytes = kept.values().map(|entry| entry.cpu_bytes).sum();
            published.entries = kept;
            (dropped, std::mem::take(&mut published.memos))
        };
        drop(dropped);
        let mut pool = lock(&self.pool);
        debug!(
            "Resetting the cache store ({} free textures)",
            pool.free_textures.values().map(Vec::len).sum::<usize>()
        );
        pool.free_textures.clear();
        pool.free_buffers.clear();
        pool.generation += 1;
        pool.allocated_bytes = 0;
    }
}

/// When the oldest free allocation of `lists` was released, and its spec.
fn oldest_free<Spec: Copy, Allocation>(
    lists: &HashMap<Spec, Vec<(Allocation, PullId)>>,
) -> Option<(PullId, Spec)> {
    lists
        .iter()
        .filter_map(|(spec, list)| list.first().map(|(_, released)| (*released, *spec)))
        .min_by_key(|(released, _)| released.0)
}

/// Moves the oldest free allocation of `spec` into `dropped`.
fn take_oldest<Spec: Hash + Eq, Allocation>(
    lists: &mut HashMap<Spec, Vec<(Allocation, PullId)>>,
    spec: Spec,
    dropped: &mut Vec<Allocation>,
) {
    if let Some(list) = lists.get_mut(&spec)
        && !list.is_empty()
    {
        dropped.push(list.remove(0).0);
    }
}

/// What a texture of `spec` takes on the GPU, every mip level included: an
/// estimate, which the driver's padding and alignment exceed a little.
fn texture_bytes(spec: &TextureSpec) -> u64 {
    // A depth-stencil format has no single block size: 4 bytes a texel at
    // most, except `Depth32FloatStencil8` (8), which this underestimates.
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
    /// The pool's generation when it was lent.
    generation: u64,
    #[derivative(Debug = "ignore")]
    pool: Weak<Mutex<Pool>>,
}

impl<Allocation: PooledAllocation> Lent<Allocation> {
    fn return_to_free_list(self) {
        // Pool gone, or cleared since: the allocation is simply dropped.
        let Some(pool) = self.pool.upgrade() else {
            return;
        };
        let mut pool = lock(&pool);
        if pool.generation != self.generation {
            return;
        }
        let released = pool.current_pull;
        Allocation::free_list(&mut pool, self.spec).push((self.allocation, released));
    }
}

trait PooledAllocation: Clone + std::fmt::Debug {
    type Spec: Copy + std::fmt::Debug + Hash + Eq;
    fn free_list(pool: &mut Pool, spec: Self::Spec) -> &mut Vec<(Self, PullId)>;
    fn released_in(frame: &mut FrameReleases) -> &mut Vec<Lent<Self>>;
}

impl PooledAllocation for wgpu::Texture {
    type Spec = TextureSpec;
    fn free_list(pool: &mut Pool, spec: TextureSpec) -> &mut Vec<(Self, PullId)> {
        pool.free_textures.entry(spec).or_default()
    }
    fn released_in(frame: &mut FrameReleases) -> &mut Vec<Lent<Self>> {
        &mut frame.textures
    }
}

impl PooledAllocation for wgpu::Buffer {
    type Spec = BufferSpec;
    fn free_list(pool: &mut Pool, spec: BufferSpec) -> &mut Vec<(Self, PullId)> {
        pool.free_buffers.entry(spec).or_default()
    }
    fn released_in(frame: &mut FrameReleases) -> &mut Vec<Lent<Self>> {
        &mut frame.buffers
    }
}

impl<Allocation: PooledAllocation> Drop for Pooled<Allocation> {
    fn drop(&mut self) {
        let mut lent = Some(Lent {
            allocation: self.0.allocation.clone(),
            spec: self.0.spec,
            generation: self.0.generation,
            pool: self.0.pool.clone(),
        });
        // Held by this thread's open frame, which may have recorded a
        // command using it; returned at once when no frame is open, or when
        // the thread is shutting down.
        let _ = OPEN_FRAMES.try_with(|frames| {
            if let Some(frame) = frames.borrow_mut().last_mut()
                && let Some(lent) = lent.take()
            {
                Allocation::released_in(frame).push(lent);
            }
        });
        if let Some(lent) = lent {
            lent.return_to_free_list();
        }
    }
}

thread_local! {
    /// What each frame open on this thread released, innermost last.
    static OPEN_FRAMES: RefCell<Vec<FrameReleases>> = const { RefCell::new(Vec::new()) };
}

/// The allocations a frame released.
#[derive(Default)]
struct FrameReleases {
    textures: Vec<Lent<wgpu::Texture>>,
    buffers: Vec<Lent<wgpu::Buffer>>,
}

impl FrameReleases {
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
    pub fn begin() -> Self {
        let depth = OPEN_FRAMES.with_borrow_mut(|frames| {
            frames.push(FrameReleases::default());
            frames.len() - 1
        });
        Self {
            depth,
            not_send: PhantomData,
        }
    }

    /// What the frame released goes to other threads, through the frame it
    /// is nested in if any, whose own commands may still read it.
    pub fn on_submitted(&self) {
        let released = OPEN_FRAMES
            .try_with(|frames| {
                let mut frames = frames.borrow_mut();
                let released = std::mem::take(frames.get_mut(self.depth)?);
                match self
                    .depth
                    .checked_sub(1)
                    .and_then(|outer| frames.get_mut(outer))
                {
                    Some(outer) => {
                        outer.textures.extend(released.textures);
                        outer.buffers.extend(released.buffers);
                        None
                    }
                    None => Some(released),
                }
            })
            .ok()
            .flatten();
        // Outside the borrow: a return locks the pool.
        if let Some(released) = released {
            released.return_to_free_lists();
        }
    }
}

impl Drop for OpenFrame {
    /// What was recorded and not submitted never runs, so what the frame
    /// released is free either way.
    fn drop(&mut self) {
        self.on_submitted();
        let _ = OPEN_FRAMES.try_with(|frames| {
            let mut frames = frames.borrow_mut();
            debug_assert_eq!(frames.len(), self.depth + 1, "frames close innermost first");
            frames.truncate(self.depth);
        });
    }
}

/// While it lives, this thread's open frames hold nothing released: for
/// what was read by no command they recorded.
struct SuspendedFrames(Vec<FrameReleases>);

impl SuspendedFrames {
    fn begin() -> Self {
        Self(
            OPEN_FRAMES
                .try_with(|frames| std::mem::take(&mut *frames.borrow_mut()))
                .unwrap_or_default(),
        )
    }
}

impl Drop for SuspendedFrames {
    fn drop(&mut self) {
        let suspended = std::mem::take(&mut self.0);
        let _ = OPEN_FRAMES.try_with(|frames| *frames.borrow_mut() = suspended);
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
        let frame = OpenFrame::begin();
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
        frame.on_submitted();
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
            warnings: Vec::new(),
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
            warnings: Vec::new(),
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

    /// A free allocation holds no content: unused for long, it goes even
    /// under the cap.
    #[test]
    fn a_free_allocation_nobody_takes_goes_whatever_the_caps() {
        let runtime = Runtime::new_headless().unwrap();
        let store = CacheStore::default();
        store.begin_pull(PullId(1));
        drop(store.acquire_texture(runtime.gpu(), &spec()).unwrap());
        let unlimited = MemoryBytes {
            vram: u64::MAX,
            ram: u64::MAX,
        };
        store.begin_pull(PullId(1 + FREE_LIFETIME_IN_PULLS));
        store.trim(unlimited);
        assert_eq!(store.bytes_in_use().vram, texture_bytes(&spec()));
        store.begin_pull(PullId(2 + FREE_LIFETIME_IN_PULLS));
        store.trim(unlimited);
        assert_eq!(store.bytes_in_use().vram, 0);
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

        store.trim(MemoryBytes {
            vram: 2 * one_texture,
            ram: u64::MAX,
        });
        assert!(store.get(old).is_none());
        assert!(store.get(recent).is_some());
        assert_eq!(store.bytes_in_use().vram, 2 * one_texture);

        store.begin_pull(PullId(4));
        assert!(store.get(used_now).is_some());
        store.trim(MemoryBytes::ZERO);
        assert!(store.get(recent).is_none());
        assert!(store.get(used_now).is_some());
        assert_eq!(store.bytes_in_use().vram, one_texture);
    }
}
