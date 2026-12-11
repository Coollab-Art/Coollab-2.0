mod open_frame;
mod pool;
#[cfg(test)]
mod tests;
mod trim;

pub(crate) use open_frame::OpenFrame;
#[cfg(test)]
pub(crate) use pool::texture_bytes;
pub use pool::{
    BufferSpec, Handover, Holding, PooledBuffer, PooledHandle, PooledTexture, Taken, TextureSpec,
    padded_buffer_size,
};

use crate::counters::RuntimeCounters;
use pool::{FreeLists, TextureAllocation};

use crate::gpu::mipmap_pipeline::{MipmapPipeline, MipmapShader};
use crate::gpu::texture_blitter::TextureBlitter;
use crate::prelude::*;
use derivative::Derivative;
use std::any::{Any, TypeId};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::Duration;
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
    // released while `keyed` is locked returns to `pool` under its own.
    #[derivative(Debug = "ignore")]
    keyed: Arc<Mutex<Keyed>>,
    #[derivative(Debug = "ignore")]
    pool: Arc<Mutex<Pool>>,
    /// What the runtime did, counted by whoever holds the store.
    counters: Arc<RuntimeCounters>,
    /// The origin of the times it ages entries and free allocations by.
    started_at: StartedAt,
}

#[derive(Debug, Clone, Copy)]
struct StartedAt(web_time::Instant);

impl Default for StartedAt {
    fn default() -> Self {
        Self(web_time::Instant::now())
    }
}

/// What the store holds by key: the published outputs, the memos and the
/// keys asked for.
#[derive(Default)]
struct Keyed {
    entries: HashMap<Key, Entry>,
    /// What the entries hold in RAM.
    cpu_bytes: u64,
    /// The pull the runtime is in: what an entry is stamped with when it is
    /// published or read, ordering the least recently used.
    current_pull: PullId,
    /// The time since the store started, when it last read its clock (at a
    /// pull, at an instantiation): what an entry's last use is dated by.
    since_start: Duration,
    /// By the memo's type and key: two types may build one key. Never
    /// trimmed: a few pipelines and plans, bounded by the formats and
    /// lengths in use.
    memos: HashMap<(TypeId, Key), Arc<dyn Any + Send + Sync>>,
    /// How many steps ran, of any simulation: what a key asked for is dated
    /// by.
    current_step: u64,
    /// The keys asked for - op outputs and uploads - and in which step: what
    /// is asked for in a single step is not worth keeping
    /// (`get_and_record_ask`).
    asked_for: HashMap<Key, u64>,
}

impl Keyed {
    /// The published outputs under `key`, marked as used this pull.
    fn get_and_mark_used(&mut self, key: Key) -> Option<Arc<KeyedOutputs>> {
        let (pull, time) = (self.current_pull, self.since_start);
        let entry = self.entries.get_mut(&key)?;
        entry.last_used = pull;
        entry.last_used_at = time;
        Some(entry.outputs.clone())
    }
}

struct Entry {
    outputs: Arc<KeyedOutputs>,
    last_used: PullId,
    last_used_at: Duration,
    retention: Retention,
    /// What its outputs hold in RAM, counted when it was published.
    cpu_bytes: u64,
}

/// How long an entry is worth keeping, from the shortest. See
/// `241-Cache Eviction by Age.md`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Retention {
    /// Dropped once unused for a while, whatever the budget: what changes
    /// with time or inputs may never be asked for again.
    UntilIdle,
    /// Kept while the budget allows: a costly constant - an op's output
    /// made of constants only - costly to make again, and never different.
    WhileBudgetAllows,
    /// What the device compiled - a shader, a pipeline, a layout, a sampler
    /// (`Traits::makes_device_objects`): kept while the budget allows, as a
    /// costly constant, and through `CacheStore::keep_only_device_objects`.
    Compiled,
}

/// Every texture and buffer the store made: how much they take, and the
/// free ones, by spec, the oldest released first.
#[derive(Default)]
struct Pool {
    free_textures: FreeLists<TextureSpec, TextureAllocation>,
    free_buffers: FreeLists<BufferSpec, wgpu::Buffer>,
    /// The store's time when it last read its clock: what a free
    /// allocation's release is dated by.
    since_start: Duration,
    generation: Generation,
    /// The bytes of every allocation of this generation still alive - lent,
    /// in an entry, or free - estimated from its spec.
    allocated_bytes: u64,
    /// What its allocations may take, as the runtime last measured it:
    /// what [`CacheStore::vram_room`] makes room under. `None`, no cap.
    vram_cap: Option<u64>,
}

/// Moves when the store is cleared: an allocation lent before is dropped
/// when released rather than returned - after a device loss it belongs to
/// the lost device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Generation(u64);

/// Whether a key was asked for in an earlier step too: only then are its
/// outputs worth keeping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyAsked {
    Again,
    FirstTime,
}

/// Bytes on the GPU and in RAM: what the store may hold, or what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
pub struct MemoryBytes {
    pub vram: u64,
    pub ram: u64,
}

impl MemoryBytes {
    const ZERO: Self = Self { vram: 0, ram: 0 };
}

/// What the store holds, by kind of output.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct CacheReport {
    /// The outputs its entries publish, by their kind (`Image`, `Shader`...).
    pub outputs_by_kind: BTreeMap<&'static str, OutputsOfKind>,
    pub entries: u64,
    /// What its allocations take on the GPU, and its entries in RAM.
    pub bytes: MemoryBytes,
    /// What is expensive to build and cheap to keep: pipelines, plans.
    pub memos: u64,
    /// Textures and buffers no one uses, kept for the next of their spec.
    pub free_textures: u64,
    pub free_buffers: u64,
}

#[derive(Debug, Clone, Copy, Default, serde::Serialize)]
pub struct OutputsOfKind {
    pub count: u64,
    pub ram_bytes: u64,
}

impl CacheStore {
    pub(crate) fn counters(&self) -> &Arc<RuntimeCounters> {
        &self.counters
    }

    /// The published outputs under `key`, marked as used this pull.
    pub fn get(&self, key: Key) -> Option<Arc<KeyedOutputs>> {
        lock(&self.keyed).get_and_mark_used(key)
    }

    /// Keeps `outputs` for whoever asks for their key next, in this
    /// simulation or another, unless outputs of that key are already kept:
    /// those may be read by a frame not submitted yet, and the same key
    /// means the same content. Call only once the commands that wrote them
    /// are submitted. A kept entry published again with a longer `retention`
    /// takes it: the same key from a function feeding it constants.
    pub(crate) fn publish(&self, outputs: Arc<KeyedOutputs>, retention: Retention) {
        let mut keyed = lock(&self.keyed);
        if let Some(entry) = keyed.entries.get_mut(&outputs.key) {
            entry.retention = entry.retention.max(retention);
            return;
        }
        let cpu_bytes = outputs.computed().map(Data::cpu_bytes).sum();
        let entry = Entry {
            outputs,
            last_used: keyed.current_pull,
            last_used_at: keyed.since_start,
            retention,
            cpu_bytes,
        };
        keyed.cpu_bytes += cpu_bytes;
        keyed.entries.insert(entry.outputs.key, entry);
    }

    /// The published outputs under `key`, marked as used this pull, and
    /// whether `key` was asked for in an earlier step - of any simulation -
    /// marked as asked for in this one. An output is published only once
    /// its key is asked for again: a key that changes every frame is never
    /// asked for twice, and keeping its outputs would fill the store for
    /// nobody. A pull also publishes some outputs as they are made, device
    /// objects among them (`CallPull::keep_and_publish`). Dated by steps, not
    /// pulls, so that the renders of a step - which ask for the step's keys
    /// again - count as the step (`219-Cache Store.md`,
    /// `223-Step and Render.md`).
    pub(crate) fn get_and_record_ask(&self, key: Key) -> (Option<Arc<KeyedOutputs>>, KeyAsked) {
        let mut keyed = lock(&self.keyed);
        let step = keyed.current_step;
        let asked = match keyed.asked_for.insert(key, step) {
            Some(asked_in) if asked_in != step => KeyAsked::Again,
            Some(_) | None => KeyAsked::FirstTime,
        };
        (keyed.get_and_mark_used(key), asked)
    }

    pub fn report(&self) -> CacheReport {
        let mut report = CacheReport::default();
        {
            let keyed = lock(&self.keyed);
            report.bytes.ram = keyed.cpu_bytes;
            report.entries = keyed.entries.len() as u64;
            report.memos = keyed.memos.len() as u64;
            for data in keyed
                .entries
                .values()
                .flat_map(|entry| entry.outputs.computed())
            {
                // The variant's name (`strum::IntoStaticStr`).
                let outputs = report
                    .outputs_by_kind
                    .entry(<&'static str>::from(data))
                    .or_default();
                outputs.count += 1;
                outputs.ram_bytes += data.cpu_bytes();
            }
        }
        // After `keyed` is released: never hold `pool` while locking `keyed`.
        let pool = lock(&self.pool);
        report.bytes.vram = pool.allocated_bytes;
        report.free_textures = pool
            .free_textures
            .values()
            .map(VecDeque::len)
            .sum::<usize>() as u64;
        report.free_buffers = pool.free_buffers.values().map(VecDeque::len).sum::<usize>() as u64;
        report
    }

    /// What the store's allocations take on the GPU, and its entries in RAM.
    pub fn bytes_in_use(&self) -> MemoryBytes {
        // Never hold `pool` while locking `keyed`: an allocation released
        // under `keyed` locks `pool`.
        let vram = lock(&self.pool).allocated_bytes;
        let ram = lock(&self.keyed).cpu_bytes;
        MemoryBytes { vram, ram }
    }

    /// A step of some simulation begins: what a key asked for from now on
    /// is dated by.
    pub fn begin_step(&self) {
        lock(&self.keyed).current_step += 1;
    }

    /// Whether it keeps outputs under `key`, without marking them used.
    #[cfg(test)]
    pub(crate) fn holds(&self, key: Key) -> bool {
        lock(&self.keyed).entries.contains_key(&key)
    }

    /// Sets what its allocations may take on the GPU: the cap
    /// [`Self::vram_room`] makes room under.
    pub fn set_vram_cap(&self, vram_in_bytes: u64) {
        lock(&self.pool).vram_cap = Some(vram_in_bytes);
    }

    /// The bytes an allocation of `wanted_in_bytes` may take on the GPU
    /// beside everything the store holds, under its cap - once it dropped
    /// what it holds unused, the least recently used first (`trim`), to
    /// make room for all of it if it can.
    pub fn vram_room(&self, wanted_in_bytes: u64) -> u64 {
        let room = || {
            let pool = lock(&self.pool);
            let cap = pool.vram_cap.unwrap_or(u64::MAX);
            (cap.saturating_sub(pool.allocated_bytes), cap)
        };
        let (free, cap) = room();
        if free >= wanted_in_bytes {
            return free;
        }
        self.trim(MemoryBytes {
            vram: cap.saturating_sub(wanted_in_bytes),
            ram: u64::MAX,
        });
        room().0
    }

    pub fn begin_pull(&self, pull: PullId) {
        lock(&self.keyed).current_pull = pull;
        self.read_clock();
    }

    /// Reads the store's clock, so what is used or released from now on is
    /// dated now: at each pull, and when a simulation is instantiated, which
    /// runs outside any pull.
    pub(crate) fn read_clock(&self) {
        self.set_time(self.started_at.0.elapsed());
    }

    /// Sets the store's time, `since_start`: what tests age entries with.
    pub(crate) fn set_time(&self, since_start: Duration) {
        lock(&self.keyed).since_start = since_start;
        lock(&self.pool).since_start = since_start;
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
            })?
        })
    }

    /// Whether [`Self::blitter`] would find `format`'s built.
    #[cfg(test)]
    pub(crate) fn has_blitter(&self, format: wgpu::TextureFormat) -> bool {
        let key = (TypeId::of::<TextureBlitter>(), Key::of(&format));
        lock(&self.keyed).memos.contains_key(&key)
    }

    /// The pipeline generating `format`'s mipmaps, each level filtered as
    /// `conversion` says, built once per format and conversion over one
    /// shared `MipmapShader`. Errs on a format it cannot render, which is
    /// then not kept.
    // TODO(Runtime) built on first use, on the UI thread when a frame first mips a format, as the
    // blitters were until `RuntimeHandle::build_blitter` built them ahead: measure whether it
    // hitches too.
    pub fn mipmap_pipeline(
        &self,
        gpu: &GpuDevice,
        format: wgpu::TextureFormat,
        conversion: TexelConversion,
    ) -> Result<Arc<MipmapPipeline>> {
        let shared = self.memo(Key::of(&()), || {
            gpu.catch_errors("create the mipmap shader", || {
                MipmapShader::new(&gpu.device)
            })?
        })?;
        self.memo(Key::of(&(format, conversion)), || {
            gpu.catch_errors("create the mipmap pipeline", || {
                MipmapPipeline::new(&gpu.device, &shared, format, conversion)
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
        let found = lock(&self.keyed).memos.get(&key).cloned();
        let memo = match found {
            Some(memo) => memo,
            None => {
                let built: Arc<dyn Any + Send + Sync> = Arc::new(build()?);
                lock(&self.keyed).memos.entry(key).or_insert(built).clone()
            }
        };
        memo.downcast::<Memo>()
            .ok()
            .internal_context("a memo was stored under another type's id")
    }

    /// Leaves the store as a fresh one, but for the pull and step it is in:
    /// for a benchmark, which measures cold caches
    /// (`72-Benchmark Cache Reset.md`, `234-Tests Benchmark.md`). Allocations
    /// still held elsewhere live on, and are dropped rather than returned when
    /// they are released.
    pub fn clear(&self) {
        let dropped = {
            let mut keyed = lock(&self.keyed);
            // Built from a default one, so a field added later is cleared too.
            let fresh = Keyed {
                current_pull: keyed.current_pull,
                since_start: keyed.since_start,
                current_step: keyed.current_step,
                ..Keyed::default()
            };
            std::mem::replace(&mut *keyed, fresh)
        };
        drop(dropped);
        self.reset_pool();
    }

    /// Drops every entry but the device objects (`Retention::Compiled`),
    /// keeping the memos and the free allocations, and forgets the keys asked
    /// for: a fresh simulation then runs every op that computes, and none
    /// that compiles, keeping what a first frame keeps - a benchmark's warm
    /// first frame.
    pub fn keep_only_device_objects(&self) {
        self.retain_entries(|entry| entry.retention == Retention::Compiled);
        lock(&self.keyed).asked_for.clear();
    }

    /// Drops what belongs to a lost device: the entries holding a GPU
    /// object, the memos (a pipeline, mostly; a plan is cheap to make again)
    /// and the free allocations. What lives on the CPU - a decoded image, a
    /// file's bytes, a parsed font - is still good.
    pub fn forget_device(&self) {
        let memos = std::mem::take(&mut lock(&self.keyed).memos);
        drop(memos);
        self.retain_entries(|entry| !entry.outputs.computed().any(Data::holds_gpu_objects));
        self.reset_pool();
    }

    /// Keeps only the entries `keep` accepts, as `HashMap::retain`.
    fn retain_entries(&self, keep: impl Fn(&Entry) -> bool) {
        let dropped: Vec<(Key, Entry)> = {
            let mut keyed = lock(&self.keyed);
            let dropped: Vec<(Key, Entry)> =
                keyed.entries.extract_if(|_, entry| !keep(entry)).collect();
            keyed.cpu_bytes = keyed.entries.values().map(|entry| entry.cpu_bytes).sum();
            dropped
        };
        // Outside the lock: the last holder of an allocation returns it to
        // the pool.
        drop(dropped);
    }

    /// Drops the free allocations and moves the generation on: what is lent
    /// now is dropped when released.
    fn reset_pool(&self) {
        let mut pool = lock(&self.pool);
        debug!(
            "Resetting the cache store ({} free textures)",
            pool.free_textures
                .values()
                .map(VecDeque::len)
                .sum::<usize>()
        );
        let fresh = Pool {
            since_start: pool.since_start,
            generation: Generation(pool.generation.0 + 1),
            vram_cap: pool.vram_cap,
            ..Pool::default()
        };
        let freed = std::mem::replace(&mut *pool, fresh);
        drop(pool);
        drop(freed);
    }
}
