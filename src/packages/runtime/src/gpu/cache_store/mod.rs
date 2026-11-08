mod open_frame;
mod pool;
#[cfg(test)]
mod tests;
mod trim;

pub(crate) use open_frame::OpenFrame;
pub use pool::{BufferSpec, PooledBuffer, PooledTexture, TextureSpec, padded_buffer_size};
#[cfg(test)]
pub(crate) use pool::texture_bytes;

use crate::gpu::mipmap_pipeline::MipmapPipeline;
use crate::gpu::texture_blitter::TextureBlitter;
use crate::prelude::*;
use derivative::Derivative;
use std::any::{Any, TypeId};
use std::sync::Mutex;
use tracing::debug;
use utils::lock;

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
    /// How many steps ran, of any simulation: what a key asked for is dated
    /// by.
    current_step: u64,
    /// The keys asked for - op outputs and uploads - and in which step: what
    /// is asked for in a single step is not worth keeping (`ask_for`).
    asked_for: HashMap<Key, u64>,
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

    /// The published outputs under `key`, marked as used this pull, and
    /// whether `key` was asked for in an earlier step - of any simulation -
    /// marked as asked for in this one. An output is published only once
    /// its key is asked for again: a key that changes every frame is never
    /// asked for twice, and keeping its outputs would fill the store for
    /// nobody. Dated by steps, not pulls, so that the renders of a step -
    /// which ask for the step's keys again - count as the step
    /// (`219-Cache Store.md`, `223-Step and Render.md`).
    pub(crate) fn ask_for(&self, key: Key) -> (Option<Arc<KeyedOutputs>>, bool) {
        let mut published = lock(&self.published);
        let pull = published.current_pull;
        let step = published.current_step;
        let asked_before = published
            .asked_for
            .insert(key, step)
            .is_some_and(|asked_in| asked_in != step);
        let found = published.entries.get_mut(&key).map(|entry| {
            entry.last_used = pull;
            entry.outputs.clone()
        });
        (found, asked_before)
    }

    /// What the store's allocations take on the GPU, and its entries in RAM:
    /// what the runtime measures its caps against.
    pub fn bytes_in_use(&self) -> MemoryBytes {
        // One lock at a time: `trim` takes them in the other order.
        let vram = lock(&self.pool).allocated_bytes;
        let ram = lock(&self.published).cpu_bytes;
        MemoryBytes { vram, ram }
    }

    /// A step of some simulation begins: what a key asked for from now on
    /// is dated by.
    pub fn begin_step(&self) {
        lock(&self.published).current_step += 1;
    }

    pub fn begin_pull(&self, pull: PullId) {
        lock(&self.published).current_pull = pull;
        lock(&self.pool).current_pull = pull;
    }

    /// The blitter writing to `format`: compiling its shader and pipeline is
    /// expensive, so it is built once per format. Errs on a format it cannot
    /// write, which is then not kept.
    pub fn blitter(
        &self,
        gpu: &GpuDevice,
        format: wgpu::TextureFormat,
    ) -> Result<Arc<TextureBlitter>> {
        self.memo(Key::of(&format), || {
            gpu.catch_errors("create the texture blitter", || {
                TextureBlitter::new(&gpu.device, format)
            })
        })
    }

    /// The pipeline generating `format`'s mipmaps, built once per format.
    /// Errs on a format it cannot render, which is then not kept.
    pub fn mipmap_pipeline(
        &self,
        gpu: &GpuDevice,
        format: wgpu::TextureFormat,
    ) -> Result<Arc<MipmapPipeline>> {
        self.memo(Key::of(&format), || {
            gpu.catch_errors("create the mipmap pipeline", || {
                MipmapPipeline::new(&gpu.device, format)
            })
        })
    }

    /// The memo under `key`, built by `build` on a miss - outside the lock,
    /// so a slow build never blocks another thread's frame - and kept only
    /// when the build succeeds. `key` says everything it is built from.
    /// Callers of one memo type that build it in several places go through
    /// one typed accessor (`blitter`), so their keys cannot disagree.
    pub fn memo<Memo: Send + Sync + 'static>(
        &self,
        key: Key,
        build: impl FnOnce() -> Result<Memo>,
    ) -> Result<Arc<Memo>> {
        let key = (TypeId::of::<Memo>(), key);
        let found = lock(&self.published).memos.get(&key).cloned();
        let memo = match found {
            Some(memo) => memo,
            None => {
                let built: Arc<dyn Any + Send + Sync> = Arc::new(build()?);
                lock(&self.published)
                    .memos
                    .entry(key)
                    .or_insert(built)
                    .clone()
            }
        };
        #[expect(clippy::unwrap_used, reason = "stored under its own type's id")]
        let memo = memo.downcast::<Memo>().ok().unwrap();
        Ok(memo)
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
