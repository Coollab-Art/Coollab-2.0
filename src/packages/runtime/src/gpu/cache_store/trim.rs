use super::open_frame::SuspendedFrames;
use super::pool::{FreeLists, texture_bytes};
use super::{CacheStore, Entry, MemoryBytes};
use crate::prelude::*;
use std::hash::Hash;
use tracing::trace;
use utils::lock;

/// How many pulls a free allocation nobody takes is kept: a couple of
/// seconds of an animated preview.
pub(super) const FREE_LIFETIME_IN_PULLS: u64 = 120;

/// How many steps a key asked for is remembered: enough for up to 16 live
/// simulations, each stepping once per frame, so that a key one asks for
/// every frame counts as asked before.
const ASKED_FOR_LIFETIME_IN_STEPS: u64 = 16;

impl CacheStore {
    /// Drops what it holds beyond `caps`: the free allocations first, the
    /// oldest released first, then the entries the least recently used
    /// first. Never an entry someone else holds - a simulation's working
    /// set, a call's root output - since evicting it frees nothing; never
    /// one the current pull used either (an upload no simulation holds). A
    /// free allocation nobody took for `FREE_LIFETIME_IN_PULLS` goes
    /// whatever the caps: it holds no content, and the size it was made for
    /// may never come back (a resized window). Also forgets the keys asked
    /// for too long ago.
    pub fn trim(&self, caps: MemoryBytes) {
        self.forget_old_asks();
        self.drop_free_allocations_beyond(caps.vram);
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
            // Outside the lock: the last holder of an allocation returns it
            // to the pool, which the next line drops.
            drop(evicted);
            self.drop_free_allocations_beyond(caps.vram);
        }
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
    /// `FREE_LIFETIME_IN_PULLS` ago.
    fn drop_free_allocations_beyond(&self, vram: u64) {
        let mut dropped_textures = Vec::new();
        let mut dropped_buffers = Vec::new();
        {
            let mut pool = lock(&self.pool);
            let pool = &mut *pool;
            let PullId(current) = pool.current_pull;
            enum Oldest {
                Texture(TextureSpec),
                Buffer(BufferSpec),
            }
            loop {
                let (PullId(released), oldest) = match (
                    oldest_free(&pool.free_textures),
                    oldest_free(&pool.free_buffers),
                ) {
                    (Some((texture_released, _)), Some((buffer_released, buffer)))
                        if buffer_released < texture_released =>
                    {
                        (buffer_released, Oldest::Buffer(buffer))
                    }
                    (Some((released, texture)), _) => (released, Oldest::Texture(texture)),
                    (None, Some((released, buffer))) => (released, Oldest::Buffer(buffer)),
                    (None, None) => break,
                };
                let is_too_old = released + FREE_LIFETIME_IN_PULLS < current;
                if pool.allocated_bytes <= vram && !is_too_old {
                    break;
                }
                let bytes = match oldest {
                    Oldest::Texture(spec) => {
                        take_oldest(&mut pool.free_textures, spec, &mut dropped_textures);
                        texture_bytes(&spec)
                    }
                    Oldest::Buffer(spec) => {
                        take_oldest(&mut pool.free_buffers, spec, &mut dropped_buffers);
                        spec.size
                    }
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

/// When the oldest free allocation of `lists` was released, and its spec.
fn oldest_free<Spec: Copy, Allocation>(
    lists: &FreeLists<Spec, Allocation>,
) -> Option<(PullId, Spec)> {
    lists
        .iter()
        .filter_map(|(spec, list)| list.front().map(|(_, released)| (*released, *spec)))
        .min_by_key(|(released, _)| *released)
}

/// Moves the oldest free allocation of `spec` into `dropped`, and forgets
/// the list once empty.
fn take_oldest<Spec: Hash + Eq, Allocation>(
    lists: &mut FreeLists<Spec, Allocation>,
    spec: Spec,
    dropped: &mut Vec<Allocation>,
) {
    let Some(list) = lists.get_mut(&spec) else {
        return;
    };
    if let Some((allocation, _)) = list.pop_front() {
        dropped.push(allocation);
    }
    if list.is_empty() {
        lists.remove(&spec);
    }
}
