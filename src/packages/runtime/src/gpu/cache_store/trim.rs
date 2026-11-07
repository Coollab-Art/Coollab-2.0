use super::open_frame::SuspendedFrames;
use super::pool::texture_bytes;
use super::{CacheStore, MemoryBytes};
use crate::prelude::*;
use std::hash::Hash;
use tracing::trace;
use utils::lock;

/// How many pulls a free allocation nobody takes is kept: a couple of
/// seconds of an animated preview.
pub(super) const FREE_LIFETIME_IN_PULLS: u64 = 120;

impl CacheStore {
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
