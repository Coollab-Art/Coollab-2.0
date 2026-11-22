use super::op_pool_snapshot::{MAX_SLOTS, grown_capacity};
use crate::prelude::*;
use slots::prelude::{IntegerValue, Value};

/// A pool's capacity grown before a frame's steps run, so that births the
/// CPU knows of - a Table's rows - fit at once instead of waiting a frame or
/// two for its counters to be read back: `capacity` when `needed` slots and
/// the `births` fit in it, else grown as a pool grows past half full
/// (`OpPoolSnapshot`). Gives that capacity, and `needed` with the births
/// added, for the next births to add to. A count only the GPU knows adds
/// nothing: its births wait for the counters' readback.
#[derive(Debug, Clone, Hash, InputPins)]
pub struct OpPresizePool {
    pub capacity: InputPin<DtyInteger>,
    /// The slots it needs before these births.
    pub needed: InputPin<DtyInteger>,
    pub births: InputPin<DtyCount>,
}

impl Execute for OpPresizePool {
    fn execute(&self, ctx: &mut GpuContext) -> Result<ExecuteOutcome> {
        let non_negative = |value: i64| -> Result<u64> {
            u64::try_from(value)
                .ok()
                .internal_context("a pool's capacity or need is negative")
        };
        let capacity = non_negative(ctx.resolve(&self.capacity)?.0)?;
        let needed = non_negative(ctx.resolve(&self.needed)?.0)?;
        let births = ctx.resolve(&self.births)?.known().unwrap_or(0);
        let (capacity, needed) = presized(capacity, needed, u64::from(births));
        let integer = |value: u64| Data::Value(Value::Integer(IntegerValue(value as i64)));
        Ok(ExecuteOutcome::Ready(vec![
            integer(capacity),
            integer(needed),
        ]))
    }
}

/// The capacity holding `needed` slots and `births` more, from `capacity`,
/// and what they need together, each at most `MAX_SLOTS`.
fn presized(capacity: u64, needed: u64, births: u64) -> (u64, u64) {
    let needed = needed.saturating_add(births).min(MAX_SLOTS);
    let capacity = match needed <= capacity {
        true => capacity,
        false => grown_capacity(capacity, needed, 0),
    };
    (capacity.min(MAX_SLOTS), needed)
}

impl OpTraits for OpPresizePool {
    const TRAITS: Traits<Self> = Traits {
        sink: false,
        callee_output: false,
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
        assert_eq!(presized(1024, 100, 900), (1024, 1000));
        assert_eq!(presized(1024, 0, 0), (1024, 0));
    }

    /// Births past it grow it before they are born, all at once, to the
    /// smallest power of two holding twice what it then needs.
    #[test]
    fn births_past_the_capacity_grow_it_exactly_before_they_are_born() {
        assert_eq!(presized(1024, 100, 10_000), (32_768, 10_100));
        // One past it: back under half full, not just big enough.
        assert_eq!(presized(1024, 1000, 25), (4096, 1025));
    }

    /// Two Tables' births add up: what the first needs is where the second
    /// starts from.
    #[test]
    fn births_of_two_tables_add_up() {
        let (capacity, needed) = presized(16, 0, 10);
        assert_eq!(presized(capacity, needed, 10), (64, 20));
    }
}
