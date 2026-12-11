use super::op_pool_snapshot::{MAX_SLOTS, grown_capacity, most_slots};
use crate::prelude::*;
use slots::prelude::{IntegerValue, Value};

/// A pool's capacity grown before a frame's steps run, so that births the
/// CPU knows of - a Table's rows - fit at once instead of waiting a frame or
/// two for its counters to be read back: `capacity` when `needed` slots and
/// the `births` fit in it, else grown as a pool grows past half full
/// (`OpPoolSnapshot`). Gives that capacity, `needed` with the births added,
/// for the next births to add to, and `births_presized` with them added
/// too, modulo 2^32. A count only the GPU knows - another pool's deaths
/// Table's - presizes nothing: its births take the frame or two the
/// counters' readback takes, the rows refused until then lost
/// (`283-Spawn from Table and Deaths Table.md`).
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPresizePool {
    pub capacity: InputPin<DtyInteger>,
    /// The slots it needs before these births.
    pub needed: InputPin<DtyInteger>,
    /// Every birth presized for so far, modulo 2^32: what its counters are
    /// stamped with (`PoolCounter::BirthsPresized`).
    pub births_presized: InputPin<DtyInteger>,
    pub births: InputPin<DtyCount>,
    /// What a slot takes on the GPU, over every buffer of it.
    pub slot_size_in_bytes: u64,
}

impl Execute for OpPresizePool {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let non_negative = |value: i64| -> Result<u64> {
            u64::try_from(value)
                .ok()
                .internal_context("a pool's capacity, need or births presized is negative")
        };
        let capacity = non_negative(ctx.resolve(&self.capacity)?.0)?;
        let needed = non_negative(ctx.resolve(&self.needed)?.0)?;
        let births_presized = non_negative(ctx.resolve(&self.births_presized)?.0)?;
        let births = u64::from(ctx.resolve(&self.births)?.known().unwrap_or(0));
        // Out of the op's key, as `OpPoolSnapshot`'s.
        let most = most_slots(
            capacity,
            self.slot_size_in_bytes,
            ctx.shared.memory_caps,
            ctx.shared.store.bytes_in_use(),
        );
        let (capacity, needed) = presized(capacity, needed, births, most);
        let births_presized = (births_presized + births) % BIRTHS_PRESIZED_MODULUS;
        let integer = |value: u64| Data::Value(Value::Integer(IntegerValue(value as i64)));
        // Order must match the compiler's `PresizePoolOutputs` field order -
        // the one link the `StaticOutputs` derive cannot make, since `runtime`
        // can't see that struct.
        Ok(ExecuteOutcome::Ready(vec![
            integer(capacity),
            integer(needed),
            integer(births_presized),
        ]))
    }
}

/// What the births presized for are counted modulo: what the GPU stamps
/// its counters with holds 32 bits.
pub(super) const BIRTHS_PRESIZED_MODULUS: u64 = 1 << 32;

/// The capacity holding `needed` slots and `births` more, from `capacity`,
/// at most `most` (`most_slots`), and what they need together, at most
/// `MAX_SLOTS`.
pub(super) fn presized(capacity: u64, needed: u64, births: u64, most: u64) -> (u64, u64) {
    let needed = needed.saturating_add(births).min(MAX_SLOTS);
    let capacity = if needed <= capacity {
        capacity
    } else {
        // Nothing waits: what it needs is all in use once born.
        grown_capacity(capacity, needed, 0)
    };
    (capacity.min(most), needed)
}

impl OpTraits for OpPresizePool {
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
    use super::*;

    /// Births fitting beside what it needs leave it as it is, half full or
    /// not: the snapshot grows it past half full, from its counters.
    #[test]
    fn births_that_fit_leave_the_capacity_as_it_is() {
        assert_eq!(presized(1024, 100, 900, MAX_SLOTS), (1024, 1000));
        assert_eq!(presized(1024, 0, 0, MAX_SLOTS), (1024, 0));
    }

    /// Births past it grow it before they are born, all at once, to the
    /// smallest power of two holding twice what it then needs.
    #[test]
    fn births_past_the_capacity_grow_it_exactly_before_they_are_born() {
        assert_eq!(presized(1024, 100, 10_000, MAX_SLOTS), (32_768, 10_100));
        // One past it: back under half full, not just big enough.
        assert_eq!(presized(1024, 1000, 25, MAX_SLOTS), (4096, 1025));
    }

    /// Two Tables' births add up: what the first needs is where the second
    /// starts from.
    #[test]
    fn births_of_two_tables_add_up() {
        let (capacity, needed) = presized(16, 0, 10, MAX_SLOTS);
        assert_eq!(presized(capacity, needed, 10, MAX_SLOTS), (64, 20));
    }

    /// Births past the room the GPU has grow it only that far: the rest are
    /// refused, still counted in what it needs.
    #[test]
    fn births_past_the_room_grow_it_only_that_far() {
        assert_eq!(presized(1024, 100, 10_000, 5000), (5000, 10_100));
    }
}
