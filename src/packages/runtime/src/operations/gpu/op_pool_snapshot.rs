use crate::prelude::*;
use slots::prelude::{BoolValue, EventValue, IntegerValue, Value};

/// What a pool of slots - a particle system's - decides from its counters,
/// read back at the end of a step (`OpReadBack`): the capacity it grows to,
/// and whether it finished. A pool grows when more than half its slots are
/// in use, or when births wait for a slot, to the smallest power of two
/// holding twice what it needs, at least twice its capacity, so it lands back
/// under half full instead of growing again at once; it never shrinks. It
/// warns past `SOFT_CAP_IN_BYTES` of slots.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPoolSnapshot {
    pub label: Option<String>,
    /// Its capacity so far: 0 before it first held a slot.
    pub capacity: InputPin<DtyInteger>,
    /// Its counters read back, at the indices `PoolCounter` names, then
    /// whatever else: empty before the first readback, which leaves it as it
    /// is.
    pub counters: InputPin<DtyBuffer<DtyInteger>>,
    /// Whether it had finished at the step before.
    pub was_finished: InputPin<DtyBool>,
    /// What it holds before its first readback, at least one slot.
    pub initial_capacity: u32,
    /// What a slot takes on the GPU, over every buffer of it.
    pub slot_size_in_bytes: u64,
}

/// A pool's counter `OpPoolSnapshot` reads, by its index among them.
#[derive(Clone, Copy, Debug)]
pub enum PoolCounter {
    /// The slots in use.
    InUse,
    /// The births waiting for a free slot.
    Waiting,
    /// Not 0 once it ended: nothing alive, nothing waiting, and every source
    /// of births ended.
    Finished,
}

impl PoolCounter {
    pub fn index(self) -> usize {
        match self {
            PoolCounter::InUse => 0,
            PoolCounter::Waiting => 1,
            PoolCounter::Finished => 2,
        }
    }
}

/// What a pool's slots may take before it warns.
pub const SOFT_CAP_IN_BYTES: u64 = 1 << 30;

impl Execute for OpPoolSnapshot {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let capacity = u64::try_from(ctx.resolve(&self.capacity)?.0)
            .ok()
            .internal_context("a pool of a negative capacity")?;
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
                in_use: counter(PoolCounter::InUse)?,
                waiting: counter(PoolCounter::Waiting)?,
                finished: counter(PoolCounter::Finished)? != 0,
            }),
        };
        let (grown, finished) = decide(capacity, self.initial_capacity, read_back.as_ref());
        if grown > u64::from(u32::MAX / 2) {
            return Err(user_error!(
                "a pool grows to {grown} slots, past the {} the GPU indexes",
                u32::MAX / 2
            )
            .fix("create fewer particles, or kill them sooner"));
        }
        if grown > capacity && grown * self.slot_size_in_bytes > SOFT_CAP_IN_BYTES {
            ctx.warn(
                user_error!(
                    "a pool grows to {grown} slots, which take {} MiB",
                    (grown * self.slot_size_in_bytes) >> 20
                )
                .fix("create fewer particles, or kill them sooner"),
            );
        }
        let integer = |value: u64| Data::Value(Value::Integer(IntegerValue(value as i64)));
        // Order must match the compiler's `PoolSnapshotOutputs` field order -
        // the one link the `StaticOutputs` derive cannot make, since `runtime`
        // can't see that struct.
        Ok(ExecuteOutcome::Ready(vec![
            integer(grown),
            integer(grown - capacity),
            Data::Value(Value::Bool(BoolValue(finished))),
            Data::Value(Value::Event(EventValue::triggered_if(just_finished(
                finished,
                was_finished,
            )))),
        ]))
    }
}

/// A pool's counters read back.
struct ReadBack {
    in_use: u64,
    waiting: u64,
    finished: bool,
}

/// The capacity a pool of `capacity` slots grows to, and whether it finished, from its counters
/// `read_back`: none before the first readback, which leaves it as it is, and unfinished.
fn decide(capacity: u64, initial: u32, read_back: Option<&ReadBack>) -> (u64, bool) {
    match read_back {
        None => (grown_capacity(capacity, initial, 0, 0), false),
        Some(read_back) => (
            grown_capacity(capacity, initial, read_back.in_use, read_back.waiting),
            read_back.finished,
        ),
    }
}

/// The capacity a pool of `capacity` slots grows to with `in_use` of them in
/// use and `waiting` births waiting for one: `initial` for a pool holding
/// none yet, unless it needs more.
fn grown_capacity(capacity: u64, initial: u32, in_use: u64, waiting: u64) -> u64 {
    let needed = in_use + waiting;
    if capacity == 0 {
        return u64::from(initial).max((2 * needed).next_power_of_two());
    }
    if 2 * in_use <= capacity && waiting == 0 {
        return capacity;
    }
    (2 * capacity).max((2 * needed).next_power_of_two())
}

/// Whether a pool `finished` this step, having not at the step before.
fn just_finished(finished: bool, was_finished: bool) -> bool {
    finished && !was_finished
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

    #[test]
    fn a_pool_holding_nothing_yet_takes_its_initial_capacity() {
        assert_eq!(grown_capacity(0, 64, 0, 0), 64);
        // Unless what waits needs more.
        assert_eq!(grown_capacity(0, 64, 0, 100), 256);
    }

    #[test]
    fn a_pool_up_to_half_full_stays_as_it_is() {
        assert_eq!(grown_capacity(64, 8, 32, 0), 64);
    }

    /// Past half full, to the smallest power of two holding twice what it
    /// needs, at least twice as many.
    #[test]
    fn a_pool_past_half_full_grows_at_least_twice() {
        assert_eq!(grown_capacity(64, 8, 33, 0), 128);
        assert_eq!(grown_capacity(64, 8, 60, 100), 512);
    }

    /// A birth waiting for a slot grows it even when it is not half full:
    /// births are never dropped.
    #[test]
    fn a_birth_waiting_grows_the_pool() {
        assert_eq!(grown_capacity(64, 8, 10, 1), 128);
    }

    /// Before its first readback - the placeholder, an empty buffer - a pool
    /// has not finished, and holds its initial capacity: its count of 0
    /// fires nothing.
    #[test]
    fn nothing_read_back_yet_is_unfinished() {
        assert_eq!(decide(0, 16, None), (16, false));
    }

    /// `finished` holds while the counters say so; its event fires on the
    /// first step it holds alone.
    #[test]
    fn the_finishing_event_fires_once() {
        let finished = ReadBack {
            in_use: 0,
            waiting: 0,
            finished: true,
        };
        let (_, now) = decide(16, 16, Some(&finished));
        assert!(now);
        assert!(just_finished(now, false));
        assert!(!just_finished(now, true));
    }
}
