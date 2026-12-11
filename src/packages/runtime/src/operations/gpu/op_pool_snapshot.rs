use super::op_presize_pool::BIRTHS_PRESIZED_MODULUS;
use crate::gpu::cache_store::CacheStore;
use crate::prelude::*;
use slots::prelude::{BoolValue, EventValue, IntegerValue, Value};
use std::num::NonZeroU32;

/// What a pool of slots - a particle system's - decides from its counters,
/// read back at the end of a frame (`OpReadBack`): the capacity it grows to,
/// at least the one its frame's steps had, and whether it finished. A pool
/// grows when more than half its slots are in use, or when births wait for a
/// slot, to the smallest power of two holding twice what it needs, at least
/// twice its capacity, so it lands back under half full instead of growing
/// again at once, at most what its memory budget has room for
/// (`capacity_within_budget`); it never shrinks. A stale snapshot - one a
/// `Live` pull shows again while the next readback runs - decides what it
/// decided before rather than growing the pool again. It also gives the slots it
/// needs: those its counters needed - in use, waiting, refused - and every
/// birth presized for since they were taken, which the next frame's births
/// known on the CPU are added to (`OpPresizePool`,
/// `283-Spawn from Table and Deaths Table.md`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPoolSnapshot {
    /// Its counters read back, at the indices `PoolCounter` names, then
    /// whatever else; none before the first readback landed, which neither
    /// grows it nor finishes it: its initial capacity, what it holds at
    /// least, unfinished.
    pub counters: InputPin<DtyOption<DtyBuffer<DtyInteger>>>,
    /// The capacity its frame's steps grew it to.
    pub capacity: InputPin<DtyInteger>,
    /// Every birth presized for up to this frame, modulo 2^32
    /// (`OpPresizePool`).
    pub births_presized: InputPin<DtyInteger>,
    /// Whether it had finished at the frame before.
    pub was_finished: InputPin<DtyBool>,
    /// What it holds before it needs more.
    pub initial_capacity: NonZeroU32,
    /// What a slot takes on the GPU, over every buffer of it.
    pub slot_size_in_bytes: u64,
}

/// A pool's counter `OpPoolSnapshot` reads, by its index among them
/// (`index`): the compiler lays out its own counters after them.
#[derive(Clone, Copy, Debug, strum::EnumCount)]
pub enum PoolCounter {
    /// The slots in use.
    InUse,
    /// The births waiting for a free slot.
    Waiting,
    /// The rows of its Tables it had no free slot for, at its frame's first
    /// step, where they are born: never born, but counted, so it grows.
    Refused,
    /// Not 0 once it ended: nothing alive, nothing waiting, and every source
    /// of births ended.
    Finished,
    /// The slots it had when its counters were taken.
    Capacity,
    /// The deaths of its last frame its deaths Table had no room for: more
    /// than its capacity, over the frame's substeps.
    DeathsDropped,
    /// Every birth presized for up to the frame its counters were taken at,
    /// modulo 2^32 (`OpPresizePool`): the snapshot adds those presized for
    /// since to what it needs.
    BirthsPresized,
}

impl PoolCounter {
    pub fn index(self) -> usize {
        self as usize
    }
}

/// The most slots a pool holds: what the GPU indexes with room for a count
/// past them.
pub const MAX_SLOTS: u64 = (u32::MAX / 2) as u64;

/// The capacity a pool of `capacity` slots of `slot_size_in_bytes` grows
/// to when it wants `wanted`: at most [`largest_capacity`], in the room the
/// store makes for it by dropping what it holds unused
/// ([`CacheStore::vram_room`]). The room is read off the op's key: a pool
/// wanting to grow reads counters read back anew each frame. See
/// `352-Pool Capped by the GPU Budget.md`.
pub(super) fn capacity_within_budget(
    store: &CacheStore,
    capacity: u64,
    wanted: u64,
    slot_size_in_bytes: u64,
) -> u64 {
    if wanted <= capacity {
        return capacity;
    }
    let room_in_bytes = store.vram_room(wanted.saturating_mul(slot_size_in_bytes));
    wanted.min(largest_capacity(
        capacity,
        slot_size_in_bytes,
        room_in_bytes,
    ))
}

/// The largest capacity a pool of `capacity` slots of `slot_size_in_bytes`
/// may grow to with `room_in_bytes` free beside everything the store holds,
/// its own buffers included, since they are still held while the grown ones
/// are copied: at most what the GPU indexes ([`MAX_SLOTS`]), never less than
/// it holds - a pool never shrinks.
pub(super) fn largest_capacity(capacity: u64, slot_size_in_bytes: u64, room_in_bytes: u64) -> u64 {
    (room_in_bytes / slot_size_in_bytes.max(1))
        .min(MAX_SLOTS)
        .max(capacity)
}

impl Execute for OpPoolSnapshot {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let counters = ctx.resolve(&self.counters)?;
        let non_negative = |value: i64| -> Result<u64> {
            u64::try_from(value)
                .ok()
                .internal_context("a pool's capacity or births presized is negative")
        };
        let steps_capacity = non_negative(ctx.resolve(&self.capacity)?.0)?;
        let births_presized = non_negative(ctx.resolve(&self.births_presized)?.0)?;
        let was_finished = ctx.resolve(&self.was_finished)?.0;
        let read_back = match counters {
            None => None,
            Some(counters) => {
                let counter = |counter: PoolCounter| -> Result<u64> {
                    match counters.element_value(counter.index())? {
                        Value::Integer(IntegerValue(value)) => u64::try_from(value)
                            .ok()
                            .internal_context("a pool's counter is negative"),
                        other => Err(internal_error!("a pool's counter is a {other:?}")),
                    }
                };
                Some(ReadBack {
                    capacity: counter(PoolCounter::Capacity)?,
                    in_use: counter(PoolCounter::InUse)?,
                    waiting: counter(PoolCounter::Waiting)?,
                    refused: counter(PoolCounter::Refused)?,
                    finished: counter(PoolCounter::Finished)? != 0,
                    deaths_dropped: counter(PoolCounter::DeathsDropped)?,
                    births_presized: counter(PoolCounter::BirthsPresized)?,
                })
            }
        };
        let wanted = decide(self.initial_capacity, read_back.as_ref(), steps_capacity);
        let capacity = capacity_within_budget(
            ctx.shared.store,
            steps_capacity,
            wanted,
            self.slot_size_in_bytes,
        );
        if wanted > capacity {
            let limit = if capacity == MAX_SLOTS {
                "the most a pool indexes".to_owned()
            } else {
                format!(
                    "what the GPU memory budget has room for ({} MiB)",
                    (capacity * self.slot_size_in_bytes) >> 20
                )
            };
            ctx.warn(
                user_error!(
                    "a pool needs {wanted} slots, but holds {capacity}, {limit}: its births wait, and the rows of its Tables past them are not spawned"
                )
                .fix("create fewer particles, or kill them sooner"),
            );
        }
        if let Some(read_back) = &read_back {
            if read_back.refused > 0 {
                ctx.warn(
                    user_error!(
                        "{} rows of a Table were not spawned this frame: the pool had no free slot for them",
                        read_back.refused
                    )
                    .fix("the pool grows for the next frames' rows: give it time, or fewer rows"),
                );
            }
            if read_back.deaths_dropped > 0 {
                ctx.warn(
                    user_error!(
                        "a frame's steps killed more particles than the pool holds: {} deaths are left out of its deaths Table",
                        read_back.deaths_dropped
                    )
                    .fix("lower the minimum rate, or let the particles live longer"),
                );
            }
        }
        let needed = needed_slots(read_back.as_ref(), births_presized);
        // Latched: only a restart, which forgets the pool, clears it.
        let finished = was_finished || read_back.is_some_and(|read_back| read_back.finished);
        // Order must match the compiler's `PoolSnapshotOutputs` field order -
        // the one link the `StaticOutputs` derive cannot make, since `runtime`
        // can't see that struct.
        Ok(ExecuteOutcome::Ready(vec![
            Data::Value(Value::Integer(IntegerValue(capacity as i64))),
            Data::Value(Value::Bool(BoolValue(finished))),
            Data::Value(Value::Event(EventValue::triggered_if(
                finished && !was_finished,
            ))),
            Data::Value(Value::Integer(IntegerValue(needed.min(MAX_SLOTS) as i64))),
        ]))
    }
}

/// A pool's counters read back.
struct ReadBack {
    capacity: u64,
    in_use: u64,
    waiting: u64,
    refused: u64,
    finished: bool,
    deaths_dropped: u64,
    births_presized: u64,
}

/// The capacity a pool wants from its counters `read_back`, at least
/// `initial` and the `steps_capacity` its frame's steps grew it to, never
/// less than it holds: `initial` before the first readback.
fn decide(initial: NonZeroU32, read_back: Option<&ReadBack>, steps_capacity: u64) -> u64 {
    let grown = read_back.map_or(0, |read_back| {
        grown_capacity(
            read_back.capacity,
            read_back.in_use,
            read_back.waiting.saturating_add(read_back.refused),
        )
    });
    grown.max(u64::from(initial.get())).max(steps_capacity)
}

/// The slots a pool needs, an upper bound: those its counters `read_back`
/// needed - in use, waiting and refused - and every birth presized for since
/// they were taken, which `births_presized` now counts. Every birth presized
/// for before the first readback.
fn needed_slots(read_back: Option<&ReadBack>, births_presized: u64) -> u64 {
    let (needed, presized_then) = read_back.map_or((0, 0), |read_back| {
        (
            (read_back.in_use)
                .saturating_add(read_back.waiting)
                .saturating_add(read_back.refused),
            read_back.births_presized,
        )
    });
    // Both modulo 2^32: the births presized for since, unless 2^32 of them were.
    let since =
        (births_presized + BIRTHS_PRESIZED_MODULUS - presized_then) % BIRTHS_PRESIZED_MODULUS;
    needed.saturating_add(since)
}

/// The capacity a pool of `capacity` slots grows to with `in_use` of them in
/// use and `waiting` births waiting for one.
pub(super) fn grown_capacity(capacity: u64, in_use: u64, waiting: u64) -> u64 {
    if 2 * in_use <= capacity && waiting == 0 {
        return capacity;
    }
    let needed = in_use.saturating_add(waiting);
    (2 * capacity).max(needed.saturating_mul(2).next_power_of_two())
}
impl OpTraits for OpPoolSnapshot {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
        makes_device_objects: false,
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::super::op_presize_pool::presized;
    use super::*;

    fn initial(slots: u32) -> NonZeroU32 {
        NonZeroU32::new(slots).unwrap()
    }

    fn read_back(capacity: u64, in_use: u64, waiting: u64) -> ReadBack {
        ReadBack {
            capacity,
            in_use,
            waiting,
            refused: 0,
            finished: false,
            deaths_dropped: 0,
            births_presized: 0,
        }
    }

    /// Before its first readback landed, and on counters of a pool holding
    /// nothing yet, a pool takes its initial capacity.
    #[test]
    fn a_pool_holding_nothing_yet_takes_its_initial_capacity() {
        assert_eq!(decide(initial(16), None, 0), 16);
        assert_eq!(decide(initial(16), Some(&read_back(0, 0, 0)), 0), 16);
        // Unless what waits needs more.
        assert_eq!(decide(initial(64), Some(&read_back(0, 0, 100)), 0), 256);
    }

    #[test]
    fn a_pool_up_to_half_full_stays_as_it_is() {
        assert_eq!(grown_capacity(64, 32, 0), 64);
    }

    /// Past half full, to the smallest power of two holding twice what it
    /// needs, at least twice as many.
    #[test]
    fn a_pool_past_half_full_grows_at_least_twice() {
        assert_eq!(grown_capacity(64, 33, 0), 128);
        assert_eq!(grown_capacity(64, 60, 100), 512);
    }

    /// A birth waiting for a slot grows it even when it is not half full:
    /// births are never dropped.
    #[test]
    fn a_birth_waiting_grows_the_pool() {
        assert_eq!(grown_capacity(64, 10, 1), 128);
    }

    /// A snapshot shown again while the next readback runs - births still
    /// waiting in it - decides what it decided the first time, which the
    /// grown pool already holds, instead of doubling it each time.
    #[test]
    fn a_stale_snapshot_does_not_grow_the_pool_again() {
        let stale = read_back(64, 10, 1);
        let first = decide(initial(8), Some(&stale), 64);
        assert_eq!(first, 128);
        assert_eq!(decide(initial(8), Some(&stale), first), first);
    }

    /// Rows refused grow it as births waiting do.
    #[test]
    fn rows_refused_grow_the_pool() {
        let refused = ReadBack {
            refused: 1,
            ..read_back(64, 10, 0)
        };
        assert_eq!(decide(initial(8), Some(&refused), 64), 128);
    }

    /// Under `Live`, a readback lands frames after its counters were taken,
    /// while the pool keeps ramping up: a Table of 1000 rows spawning at each
    /// frame, nothing dying. Presized from what that readback needed and the
    /// births presized for since, each frame's rows always fit.
    #[test]
    fn a_live_pool_ramping_up_loses_no_rows() {
        const ROWS: u64 = 1000;
        const LAG_IN_FRAMES: usize = 3;
        let initial = initial(1024);
        let (mut capacity, mut needed, mut births_presized) = (u64::from(initial.get()), 0, 0);
        let mut in_use = 0;
        let mut taken = Vec::new();
        for frame in 0..30_usize {
            let (steps_capacity, _) = presized(capacity, needed, ROWS);
            births_presized += ROWS;
            assert!(
                in_use + ROWS <= steps_capacity,
                "frame {frame}: {} rows refused",
                in_use + ROWS - steps_capacity
            );
            in_use += ROWS;
            taken.push(ReadBack {
                in_use,
                births_presized,
                ..read_back(steps_capacity, 0, 0)
            });
            let landed = frame
                .checked_sub(LAG_IN_FRAMES)
                .map(|taken_at| &taken[taken_at]);
            capacity = decide(initial, landed, steps_capacity);
            needed = needed_slots(landed, births_presized);
        }
    }

    /// A pool grows only into the room the store has beside what it holds.
    #[test]
    fn a_pool_grows_only_into_the_room_the_gpu_has() {
        assert_eq!(largest_capacity(64, 100, 60_000), 600);
    }

    /// With no room left, a pool keeps what it holds rather than shrinking.
    #[test]
    fn a_pool_with_no_room_keeps_its_capacity() {
        assert_eq!(largest_capacity(64, 100, 0), 64);
    }

    /// Unbounded, only what the GPU indexes limits it.
    #[test]
    fn an_unbounded_pool_stops_at_what_the_gpu_indexes() {
        assert_eq!(largest_capacity(64, 4, u64::MAX), MAX_SLOTS);
    }

    /// The births presized for count modulo 2^32: those since a readback
    /// still count across the wrap.
    #[test]
    fn births_presized_since_count_across_the_wrap() {
        let taken = ReadBack {
            births_presized: BIRTHS_PRESIZED_MODULUS - 10,
            ..read_back(64, 5, 0)
        };
        assert_eq!(needed_slots(Some(&taken), 20), 5 + 30);
    }
}
