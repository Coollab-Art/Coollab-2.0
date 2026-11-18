use crate::prelude::*;
use std::collections::HashMap;
use std::num::NonZeroUsize;

/// One value a state was given, and the step that wrote it.
#[derive(Debug, Clone)]
pub struct StateEntry {
    pub step: u64,
    /// Keyed, so a read of it is keyed by what it holds, whatever its type.
    pub value: KeyedData,
}

/// A bounded, sparse history of one state's values, in ascending step order:
/// a step that left the value unchanged leaves no entry, so a lookup returns
/// the newest entry at or before its step.
#[derive(Debug, Default)]
pub struct StateHistory {
    entries: Vec<StateEntry>,
}

/// Why a state read misses, and outputs its state's initial value instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StateMiss {
    /// `steps_ago` is below 1: the past starts a step back.
    NotInThePast,
    /// Further back than the `depth` steps the state keeps.
    TooFarBack { depth: NonZeroUsize },
    /// Nothing was written that far back yet.
    NotWrittenYet,
}

/// The entry a read in step `step` sees `steps_ago` back, in `history`, of a
/// state keeping `depth` steps: what a state read outputs, and what the key
/// pass keys it by. A read beyond the depth misses even while an entry is
/// still kept, so a read keyed before this step's write and run after it
/// agree.
pub(crate) fn sample_state(
    history: Option<&StateHistory>,
    step: u64,
    steps_ago: i64,
    depth: NonZeroUsize,
) -> std::result::Result<&StateEntry, StateMiss> {
    let Some(ago) = u64::try_from(steps_ago).ok().filter(|&ago| ago >= 1) else {
        return Err(StateMiss::NotInThePast);
    };
    if ago > depth.get() as u64 {
        return Err(StateMiss::TooFarBack { depth });
    }
    history
        .zip(step.checked_sub(ago))
        .and_then(|(history, target)| history.sample(target))
        .ok_or(StateMiss::NotWrittenYet)
}

impl StateHistory {
    /// Append this step's value, then evict entries too old to ever answer a
    /// `steps_ago <= history_depth` lookup.
    fn write(&mut self, history_depth: NonZeroUsize, step: u64, value: KeyedData) {
        self.entries.push(StateEntry { step, value });
        self.trim_to_depth(history_depth, step);
    }

    /// Keeps `history_depth` steps of the past, as seen from step `step`.
    fn trim_to_depth(&mut self, history_depth: NonZeroUsize, step: u64) {
        // Future lookups query `target` in `[step - history_depth, step - 1]`
        // and resolve to the largest entry `<= target`. So we may drop
        // everything strictly older than the largest entry `<= step -
        // history_depth`.
        let Some(oldest_needed) = step.checked_sub(history_depth.get() as u64) else {
            return;
        };
        if let Some(cut) = self
            .entries
            .iter()
            .rposition(|entry| entry.step <= oldest_needed)
        {
            self.entries.drain(0..cut);
        }
    }

    /// The newest entry at or before `target`, an absolute step. `None` when
    /// nothing was written that far back yet, or `target` predates everything
    /// still kept.
    fn sample(&self, target: u64) -> Option<&StateEntry> {
        self.entries.iter().rev().find(|entry| entry.step <= target)
    }

    /// The newest entry, whatever step wrote it.
    #[cfg(test)]
    pub(crate) fn newest(&self) -> Option<&StateEntry> {
        self.entries.last()
    }
}

/// A simulation's states, by the call they belong to and their `StateId`:
/// the same function called from two places keeps two. `StateWrite` ops
/// populate them; `StateRead` ops query them. See `227-State Node.md`.
#[derive(Debug, Default)]
pub struct StateStore {
    histories: HashMap<CallPath, HashMap<StateId, StateHistory>>,
}

impl StateStore {
    /// Record `value` as `id`'s value in step `step`, keeping `history_depth`
    /// steps of its past.
    pub fn write(
        &mut self,
        path: &CallPath,
        id: StateId,
        history_depth: NonZeroUsize,
        step: u64,
        value: KeyedData,
    ) {
        self.histories
            .entry(path.clone())
            .or_default()
            .entry(id)
            .or_default()
            .write(history_depth, step, value);
    }

    pub fn history(&self, path: &CallPath, id: StateId) -> Option<&StateHistory> {
        self.histories.get(path)?.get(&id)
    }

    /// The histories of `previous` that `new_depth` gives a depth, each
    /// trimmed to it as seen from its call's last step (`steps_of`); the
    /// others dropped.
    pub(crate) fn carried_over(
        previous: StateStore,
        steps_of: impl Fn(&CallPath) -> u64,
        mut new_depth: impl FnMut(&CallPath, StateId) -> Result<Option<NonZeroUsize>>,
    ) -> Result<StateStore> {
        let mut carried = StateStore::default();
        for (path, histories) in previous.histories {
            let mut kept = HashMap::new();
            let step = steps_of(&path);
            for (id, mut history) in histories {
                let Some(history_depth) = new_depth(&path, id)? else {
                    continue;
                };
                history.trim_to_depth(history_depth, step);
                kept.insert(id, history);
            }
            if !kept.is_empty() {
                carried.histories.insert(path, kept);
            }
        }
        Ok(carried)
    }

    #[cfg(test)]
    pub fn history_count(&self) -> usize {
        self.histories.values().map(HashMap::len).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slots::prelude::{IntegerValue, Value};

    fn dummy_value() -> KeyedData {
        // Any data is enough: these tests never touch the GPU.
        KeyedData {
            key: Key::of(&0u8),
            data: Data::Value(Value::Integer(IntegerValue(0))),
        }
    }

    fn depth(steps: usize) -> NonZeroUsize {
        NonZeroUsize::new(steps).unwrap()
    }

    /// A miss before anything is written, then a hit on the exact step,
    /// and the "largest step <= target" rule across a gap.
    #[test]
    fn sparse_lookup_picks_largest_not_newer_than_target() {
        let mut store = StateStore::default();
        let id = StateId(0);
        assert!(store.history(&CallPath::entry(), id).is_none());

        let deep = depth(100); // Deep enough that nothing is evicted during this test.
        store.write(&CallPath::entry(), id, deep, 1, dummy_value());
        // A gap: nothing written in steps 2 and 3 (value unchanged), step 4 differs.
        store.write(&CallPath::entry(), id, deep, 4, dummy_value());

        let history = store.history(&CallPath::entry(), id).unwrap();
        assert!(history.sample(0).is_none()); // before any entry
        assert_eq!(history.sample(1).unwrap().step, 1);
        assert_eq!(history.sample(3).unwrap().step, 1); // largest <= 3 is step 1
        assert_eq!(history.sample(4).unwrap().step, 4);
        assert_eq!(history.sample(10).unwrap().step, 4);
    }

    /// Within one step the write stores this step's entry, but a
    /// `steps_ago = 1` read targets `step - 1` - so reading *after* the write
    /// still yields the last step's value, never the one just written. This is
    /// what makes the read/write order within a step irrelevant (unlike a
    /// ping-pong swap).
    #[test]
    fn reading_one_step_ago_ignores_this_steps_write() {
        let mut store = StateStore::default();
        let id = StateId(0);
        // Step 4 (the last step), then step 5 (this step) written first.
        store.write(&CallPath::entry(), id, depth(1), 4, dummy_value());
        store.write(&CallPath::entry(), id, depth(1), 5, dummy_value());
        let history = store.history(&CallPath::entry(), id).unwrap();
        // "1 step ago" from step 5 -> target 4 -> the last step, not 5. And
        // crucially the write in step 5 did NOT evict step 4 (the entry the
        // read needs) - eviction keeps everything back to `step - history_depth`.
        assert_eq!(sample_state(Some(history), 5, 1, depth(1)).unwrap().step, 4);

        // And with only this step written (no last step yet), a 1-ago read
        // misses entirely - the current write never masquerades as "1 step ago".
        let mut store = StateStore::default();
        store.write(&CallPath::entry(), id, depth(1), 5, dummy_value());
        let history = store.history(&CallPath::entry(), id);
        assert_eq!(
            sample_state(history, 5, 1, depth(1)).err(),
            Some(StateMiss::NotWrittenYet)
        );
    }

    /// Old entries that can no longer answer a `steps_ago <= history_depth`
    /// lookup are evicted, but the boundary entry is kept so a gap query still
    /// resolves.
    #[test]
    fn evicts_entries_too_old_to_be_useful() {
        let mut store = StateStore::default();
        let id = StateId(0);
        for step in 0..10 {
            store.write(&CallPath::entry(), id, depth(2), step, dummy_value());
        }
        let history = store.history(&CallPath::entry(), id).unwrap();
        // In step 9 with a depth of 2, the boundary is step 7. Eviction is
        // tight on both sides: step 6 (one below the boundary) IS evicted, so
        // we never keep more than needed; step 7 (the furthest-back read,
        // target 7) survives, so that read still hits after the write in 9,
        // never missing.
        assert!(history.sample(6).is_none()); // just below the boundary -> evicted
        assert_eq!(history.sample(7).unwrap().step, 7);
        assert_eq!(history.sample(8).unwrap().step, 8);
    }

    /// A history carried over to a shallower declaration keeps no more than
    /// the new depth needs; one carried to no depth at all is dropped.
    #[test]
    fn a_history_carried_over_is_trimmed_to_its_new_depth() {
        let mut store = StateStore::default();
        let (kept, dropped) = (StateId(0), StateId(1));
        for step in 1..=5 {
            store.write(&CallPath::entry(), kept, depth(4), step, dummy_value());
            store.write(&CallPath::entry(), dropped, depth(4), step, dummy_value());
        }
        let store =
            StateStore::carried_over(store, |_| 5, |_, id| Ok((id == kept).then_some(depth(1))))
                .unwrap();
        assert!(store.history(&CallPath::entry(), dropped).is_none());
        let history = store.history(&CallPath::entry(), kept).unwrap();
        assert!(history.sample(3).is_none());
        assert_eq!(history.sample(4).unwrap().step, 4);
    }

    /// A read further back than the depth misses even when the entry it
    /// would land on is still kept - as the boundary entry of a sparse
    /// history is - so it does not hit before this step's write evicts that
    /// entry and miss after.
    #[test]
    fn a_read_beyond_the_depth_misses_while_its_entry_is_kept() {
        let mut store = StateStore::default();
        let id = StateId(0);
        store.write(&CallPath::entry(), id, depth(1), 1, dummy_value());
        let history = store.history(&CallPath::entry(), id);
        assert_eq!(sample_state(history, 3, 1, depth(1)).unwrap().step, 1);
        assert_eq!(
            sample_state(history, 3, 2, depth(1)).err(),
            Some(StateMiss::TooFarBack { depth: depth(1) })
        );
    }

    #[test]
    fn a_read_of_this_step_or_later_misses() {
        let mut store = StateStore::default();
        let id = StateId(0);
        store.write(&CallPath::entry(), id, depth(1), 1, dummy_value());
        let history = store.history(&CallPath::entry(), id);
        assert_eq!(
            sample_state(history, 1, 0, depth(1)).err(),
            Some(StateMiss::NotInThePast)
        );
    }
}
