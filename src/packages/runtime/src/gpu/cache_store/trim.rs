use super::open_frame::SuspendedFrames;
use super::pool::{FreeLists, PooledAllocation};
use super::{CacheStore, Entry, MemoryBytes, Retention};
use crate::counters::Counter;
use crate::prelude::*;
use std::time::Duration;
use tracing::trace;
use utils::lock;

/// How long a free allocation nobody takes is kept: the size it was made
/// for may never come back (a resized window).
pub(super) const FREE_LIFETIME: Duration = Duration::from_secs(2);

/// How long an entry kept `UntilIdle` stays unused before it goes, whatever
/// the budget: a first guess (`241-Cache Eviction by Age.md`).
pub(super) const IDLE_LIFETIME: Duration = Duration::from_secs(10);

/// How many steps a key asked for is remembered: enough for up to 16 live
/// simulations, each stepping once per frame, so that a key one asks for
/// every frame counts as asked before.
const ASKED_FOR_LIFETIME_IN_STEPS: u64 = 16;

impl CacheStore {
    /// Drops what it holds beyond `caps`: the free allocations first, the
    /// oldest released first, then the entries the least recently used
    /// first. Never an entry someone else holds - a simulation's working
    /// set, a call's root output - since evicting it frees nothing; never
    /// one the current pull used either (an upload no simulation holds).
    /// Whatever the caps, a free allocation nobody took for `FREE_LIFETIME`
    /// goes - it holds no content - and so does an entry kept `UntilIdle`
    /// unused for `IDLE_LIFETIME`. Also forgets the keys asked for too long
    /// ago.
    #[tracing::instrument(skip_all)]
    pub fn trim(&self, caps: MemoryBytes) {
        self.forget_old_asks();
        self.evict_idle_entries();
        self.drop_free_allocations_beyond(caps.vram);
        // Under both caps, the common case after a pull: not worth sorting
        // every entry.
        if lock(&self.pool).allocated_bytes <= caps.vram && lock(&self.keyed).cpu_bytes <= caps.ram
        {
            return;
        }
        // An entry the current pull did not use is read by no command this
        // thread's open frame recorded: what it holds is free at once.
        let _suspended = SuspendedFrames::begin();
        for key in self.eviction_candidates() {
            let is_over_vram = lock(&self.pool).allocated_bytes > caps.vram;
            let evicted = {
                let mut keyed = lock(&self.keyed);
                let is_over_ram = keyed.cpu_bytes > caps.ram;
                if !is_over_vram && !is_over_ram {
                    return;
                }
                let frees_what_is_over = keyed.entries.get(&key).is_some_and(|entry| {
                    (is_over_vram && entry.pooled_bytes_held_alone() > 0)
                        || (is_over_ram && entry.cpu_bytes > 0)
                });
                if !frees_what_is_over {
                    continue;
                }
                let evicted = keyed.entries.remove(&key);
                if let Some(entry) = &evicted {
                    keyed.cpu_bytes -= entry.cpu_bytes;
                }
                evicted
            };
            if evicted.is_some() {
                self.counters().add(Counter::Evictions, 1);
            }
            // Outside the lock: the last holder of an allocation returns it
            // to the pool, which the next line drops.
            drop(evicted);
            self.drop_free_allocations_beyond(caps.vram);
        }
    }

    /// Drops the entries kept `UntilIdle` that nobody used for
    /// `IDLE_LIFETIME` and only the store holds.
    fn evict_idle_entries(&self) {
        let evicted: Vec<Entry> = {
            let mut keyed = lock(&self.keyed);
            let now = keyed.since_start;
            let idle: Vec<Key> = keyed
                .entries
                .iter()
                .filter(|(_, entry)| {
                    entry.retention == Retention::UntilIdle
                        && entry.last_used_at + IDLE_LIFETIME < now
                        && entry.is_held_by_the_store_alone()
                })
                .map(|(key, _)| *key)
                .collect();
            let evicted: Vec<Entry> = idle
                .iter()
                .filter_map(|key| keyed.entries.remove(key))
                .collect();
            keyed.cpu_bytes -= evicted.iter().map(|entry| entry.cpu_bytes).sum::<u64>();
            evicted
        };
        if evicted.is_empty() {
            return;
        }
        self.counters()
            .add(Counter::IdleEvictions, evicted.len() as u64);
        // Outside the lock, and its allocations free at once: no command this
        // pull recorded reads an entry it did not use.
        let _suspended = SuspendedFrames::begin();
        drop(evicted);
    }

    fn forget_old_asks(&self) {
        let mut keyed = lock(&self.keyed);
        let current = keyed.current_step;
        keyed
            .asked_for
            .retain(|_, asked_in| *asked_in + ASKED_FOR_LIFETIME_IN_STEPS > current);
    }

    /// The entries the current pull did not use and only the store holds,
    /// the least recently used first.
    fn eviction_candidates(&self) -> Vec<Key> {
        let keyed = lock(&self.keyed);
        let mut candidates: Vec<(PullId, Key)> = keyed
            .entries
            .iter()
            .filter(|(_, entry)| {
                entry.last_used != keyed.current_pull && entry.is_held_by_the_store_alone()
            })
            .map(|(key, entry)| (entry.last_used, *key))
            .collect();
        candidates.sort_by_key(|(last_used, _)| *last_used);
        candidates.into_iter().map(|(_, key)| key).collect()
    }

    /// Drops free allocations, the oldest released first, while the
    /// allocations take more than `vram`, and those released more than
    /// `FREE_LIFETIME` ago.
    fn drop_free_allocations_beyond(&self, vram: u64) {
        let mut dropped_textures = Vec::new();
        let mut dropped_buffers = Vec::new();
        {
            let mut pool = lock(&self.pool);
            let pool = &mut *pool;
            let now = pool.since_start;
            loop {
                let (released, is_texture_older) = match (
                    oldest_free(&pool.free_textures),
                    oldest_free(&pool.free_buffers),
                ) {
                    (Some(texture_released), Some(buffer_released)) => (
                        texture_released.min(buffer_released),
                        texture_released <= buffer_released,
                    ),
                    (Some(released), None) => (released, true),
                    (None, Some(released)) => (released, false),
                    (None, None) => break,
                };
                let is_too_old = released + FREE_LIFETIME < now;
                if pool.allocated_bytes <= vram && !is_too_old {
                    break;
                }
                let bytes = if is_texture_older {
                    take_oldest(&mut pool.free_textures, &mut dropped_textures)
                } else {
                    take_oldest(&mut pool.free_buffers, &mut dropped_buffers)
                };
                pool.allocated_bytes = pool.allocated_bytes.saturating_sub(bytes);
            }
        }
        if !dropped_textures.is_empty() || !dropped_buffers.is_empty() {
            trace!(
                "Dropped {} free textures and {} free buffers, over the budget or unused for a while",
                dropped_textures.len(),
                dropped_buffers.len()
            );
        }
    }
}

impl Entry {
    /// Nobody but the store holds its outputs: evicting it frees them.
    fn is_held_by_the_store_alone(&self) -> bool {
        Arc::strong_count(&self.outputs) == 1
    }

    /// What evicting it returns to the free lists: the pooled allocations
    /// its outputs alone hold. A shader or a pipeline is not counted, nor
    /// is an allocation something else also holds.
    fn pooled_bytes_held_alone(&self) -> u64 {
        self.outputs
            .outputs
            .iter()
            .map(Data::pooled_bytes_held_alone)
            .sum()
    }
}

/// When the oldest free allocation of `lists` was released.
fn oldest_free<Spec, Allocation>(lists: &FreeLists<Spec, Allocation>) -> Option<Duration> {
    lists
        .values()
        .filter_map(|list| list.front().map(|(_, released)| *released))
        .min()
}

/// Moves the oldest free allocation of `lists` into `dropped`, forgets its
/// list once empty, and says what it took.
fn take_oldest<Allocation: PooledAllocation>(
    lists: &mut FreeLists<Allocation::Spec, Allocation>,
    dropped: &mut Vec<Allocation>,
) -> u64 {
    let Some(spec) = lists
        .iter()
        .filter_map(|(spec, list)| list.front().map(|(_, released)| (*released, *spec)))
        .min_by_key(|(released, _)| *released)
        .map(|(_, spec)| spec)
    else {
        return 0;
    };
    let Some(list) = lists.get_mut(&spec) else {
        return 0;
    };
    if let Some((allocation, _)) = list.pop_front() {
        dropped.push(allocation);
    }
    if list.is_empty() {
        lists.remove(&spec);
    }
    Allocation::bytes(&spec)
}
