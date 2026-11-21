use crate::prelude::*;
use slots::prelude::{BoolValue, EventValue, IntegerValue, Value};
use std::num::NonZeroU32;

/// What a pool of slots - a particle system's - decides from its counters,
/// read back at the end of a frame (`OpReadBack`): the capacity it grows to,
/// and whether it finished. A pool grows when more than half its slots are
/// in use, or when births wait for a slot, to the smallest power of two
/// holding twice what it needs, at least twice its capacity, so it lands back
/// under half full instead of growing again at once; it never shrinks. The
/// capacity it decides is from the counters' alone, the capacity they were
/// taken at included, so a stale snapshot - one a `Live` pull shows again
/// while the next readback runs - decides what it decided before, which the
/// pool already holds, rather than growing it again. It warns past
/// `SOFT_CAP_IN_BYTES` of slots, and holds at `MAX_SLOTS`, where births wait.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPoolSnapshot {
    pub label: Option<String>,
    /// Its counters read back, at the indices `PoolCounter` names, then
    /// whatever else. Empty before the first readback is done - the
    /// placeholder `OpReadBack` shows, which no read back counters are, since
    /// they always hold every `PoolCounter` - which decides its initial
    /// capacity, unfinished.
    pub counters: InputPin<DtyBuffer<DtyInteger>>,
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
    /// Not 0 once it ended: nothing alive, nothing waiting, and every source
    /// of births ended.
    Finished,
    /// The slots it had when its counters were taken.
    Capacity,
}

impl PoolCounter {
    pub fn index(self) -> usize {
        self as usize
    }
}

/// What a pool's slots may take before it warns.
pub const SOFT_CAP_IN_BYTES: u64 = 1 << 30;

/// The most slots a pool holds: what the GPU indexes with room for a count
/// past them.
pub const MAX_SLOTS: u64 = (u32::MAX / 2) as u64;

impl Execute for OpPoolSnapshot {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let counters = ctx.resolve(&self.counters)?;
        let was_finished = ctx.resolve(&self.was_finished)?.0;
        let counter = |counter: PoolCounter| -> Result<u64> {
            match counters.element_value(counter.index())? {
                Value::Integer(IntegerValue(value)) => u64::try_from(value)
                    .ok()
                    .internal_context("a pool's counter is negative"),
                other => Err(internal_error!("a pool's counter is a {other:?}")),
            }
        };
        let read_back = match counters.known_len()? {
            0 => None,
            _ => Some(ReadBack {
                capacity: counter(PoolCounter::Capacity)?,
                in_use: counter(PoolCounter::InUse)?,
                waiting: counter(PoolCounter::Waiting)?,
                finished: counter(PoolCounter::Finished)? != 0,
            }),
        };
        let wanted = decide(self.initial_capacity, read_back.as_ref());
        let capacity = wanted.min(MAX_SLOTS);
        if wanted > MAX_SLOTS {
            ctx.warn(
                user_error!(
                    "a pool needs {wanted} slots, past the {MAX_SLOTS} the GPU indexes: its births wait"
                )
                .fix("create fewer particles, or kill them sooner"),
            );
        } else if capacity * self.slot_size_in_bytes > SOFT_CAP_IN_BYTES {
            ctx.warn(
                user_error!(
                    "a pool holds {capacity} slots, which take {} MiB",
                    (capacity * self.slot_size_in_bytes) >> 20
                )
                .fix("create fewer particles, or kill them sooner"),
            );
        }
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
        ]))
    }
}

/// A pool's counters read back.
struct ReadBack {
    capacity: u64,
    in_use: u64,
    waiting: u64,
    finished: bool,
}

/// The capacity a pool wants from its counters `read_back`, at least
/// `initial`: `initial` before the first readback.
fn decide(initial: NonZeroU32, read_back: Option<&ReadBack>) -> u64 {
    let grown = read_back.map_or(0, |read_back| {
        grown_capacity(read_back.capacity, read_back.in_use, read_back.waiting)
    });
    grown.max(u64::from(initial.get()))
}

/// The capacity a pool of `capacity` slots grows to with `in_use` of them in
/// use and `waiting` births waiting for one.
fn grown_capacity(capacity: u64, in_use: u64, waiting: u64) -> u64 {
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
        warmable: true,
        reads_files: false,
        placeholder_while_pending: |_| None,
        keying: Keying::Kind(|_| KeyKind::Pure),
        config_key: |op, _| Ok(Key::of(op)),
        audio_input_duration: |_| None,
        unsupported: || None,
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn initial(slots: u32) -> NonZeroU32 {
        NonZeroU32::new(slots).unwrap()
    }

    fn read_back(capacity: u64, in_use: u64, waiting: u64) -> ReadBack {
        ReadBack {
            capacity,
            in_use,
            waiting,
            finished: false,
        }
    }

    /// Before its first readback - the placeholder, an empty buffer - and
    /// on counters of a pool holding nothing yet, a pool takes its initial
    /// capacity.
    #[test]
    fn a_pool_holding_nothing_yet_takes_its_initial_capacity() {
        assert_eq!(decide(initial(16), None), 16);
        assert_eq!(decide(initial(16), Some(&read_back(0, 0, 0))), 16);
        // Unless what waits needs more.
        assert_eq!(decide(initial(64), Some(&read_back(0, 0, 100))), 256);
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
        let first = decide(initial(8), Some(&stale));
        assert_eq!(first, 128);
        assert_eq!(decide(initial(8), Some(&stale)), first);
    }
}
