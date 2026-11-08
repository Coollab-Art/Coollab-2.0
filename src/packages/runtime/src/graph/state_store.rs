use crate::prelude::*;
use std::collections::HashMap;

/// One value a state was given, and the step that wrote it.
#[derive(Debug, Clone)]
pub struct StateEntry {
    pub step: u64,
    /// Keyed, so a read of it is keyed by what it holds, whatever its type.
    pub value: KeyedData,
}

/// A sparse, bounded history of one state's values. Entries are kept in
/// ascending `step` order. It's sparse - one entry per content change -
/// because the writer (`OpStateWrite`) only runs when its key changes, so it
/// only writes when the value actually changed; a step with an unchanged
/// value leaves no entry (it equals the previous one). Owns `history_depth`
/// (the furthest back a reader may look).
#[derive(Debug)]
pub struct StateHistory {
    entries: Vec<StateEntry>,
    history_depth: usize,
}

impl StateHistory {
    fn new(history_depth: usize) -> Self {
        Self {
            entries: Vec::new(),
            history_depth,
        }
    }

    /// Append this step's value, then evict entries too old to ever answer a
    /// `frames_ago <= history_depth` lookup.
    fn write(&mut self, step: u64, value: KeyedData) {
        self.entries.push(StateEntry { step, value });
        // Future lookups query `target` in `[step - history_depth, step - 1]`
        // and resolve to the largest entry `<= target`. So we may drop
        // everything strictly older than the largest entry `<= step -
        // history_depth`.
        let Some(oldest_needed) = step.checked_sub(self.history_depth as u64) else {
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

    /// The newest entry at or before `target` (an *absolute* step, not a
    /// `frames_ago` offset). `None` when nothing was written that far back
    /// yet, or `target` predates everything still kept.
    pub fn sample(&self, target: u64) -> Option<&StateEntry> {
        self.entries.iter().rev().find(|entry| entry.step <= target)
    }
}

/// A simulation's states, by the call they belong to and their `StateId`:
/// the same function called from two places keeps two. `StateWrite` ops
/// populate them; `StateRead` ops query them. See `227-State Node.md`.
#[derive(Debug, Default)]
pub struct StateStore {
    histories: HashMap<(CallPath, StateId), StateHistory>,
}

impl StateStore {
    /// Record `value` as `id`'s value in step `step` (creating its history,
    /// `history_depth` deep, on first use).
    pub fn write(
        &mut self,
        path: CallPath,
        id: StateId,
        history_depth: usize,
        step: u64,
        value: KeyedData,
    ) {
        self.histories
            .entry((path, id))
            .or_insert_with(|| StateHistory::new(history_depth))
            .write(step, value);
    }

    pub fn get(&self, path: CallPath, id: StateId) -> Option<&StateHistory> {
        self.histories.get(&(path, id))
    }

    #[cfg(test)]
    pub fn history_count(&self) -> usize {
        self.histories.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use values::prelude::{IntValue, Value};

    fn dummy_value() -> KeyedData {
        // Any data is enough: these tests never touch the GPU.
        KeyedData {
            key: Key::of(&0u8),
            data: Data::Value(Value::Int(IntValue(0))),
        }
    }

    /// A miss before anything is written, then a hit on the exact step,
    /// and the "largest step <= target" rule across a gap.
    #[test]
    fn sparse_lookup_picks_largest_not_newer_than_target() {
        let mut store = StateStore::default();
        let id = StateId(0);
        // Deep enough that nothing is evicted during this test.
        assert!(store.get(CallPath::entry(), id).is_none());

        store.write(CallPath::entry(), id, 100, 1, dummy_value());
        // A gap: nothing written in steps 2 and 3 (value unchanged), step 4 differs.
        store.write(CallPath::entry(), id, 100, 4, dummy_value());

        let history = store.get(CallPath::entry(), id).unwrap();
        assert!(history.sample(0).is_none()); // before any entry
        assert_eq!(history.sample(1).unwrap().step, 1);
        assert_eq!(history.sample(3).unwrap().step, 1); // largest <= 3 is step 1
        assert_eq!(history.sample(4).unwrap().step, 4);
        assert_eq!(history.sample(10).unwrap().step, 4);
    }

    /// Within one step the write stores this step's entry, but a
    /// `frames_ago = 1` read targets `step - 1` - so reading *after* the write
    /// still yields the last step's value, never the one just written. This is
    /// what makes the read/write order within a step irrelevant (unlike a
    /// ping-pong swap).
    #[test]
    fn reading_one_step_ago_ignores_this_steps_write() {
        let mut store = StateStore::default();
        let id = StateId(0);
        // Step 4 (the last step), then step 5 (this step) written first.
        store.write(CallPath::entry(), id, 1, 4, dummy_value());
        store.write(CallPath::entry(), id, 1, 5, dummy_value());
        let history = store.get(CallPath::entry(), id).unwrap();
        // "1 step ago" from step 5 -> target 4 -> the last step, not 5. And
        // crucially the write in step 5 did NOT evict step 4 (the entry the
        // read needs) - eviction keeps everything back to `step - history_depth`.
        assert_eq!(history.sample(5 - 1).unwrap().step, 4);

        // And with only this step written (no last step yet), a 1-ago read
        // misses entirely - the current write never masquerades as "1 step ago".
        let mut store = StateStore::default();
        store.write(CallPath::entry(), id, 1, 5, dummy_value());
        assert!(
            store
                .get(CallPath::entry(), id)
                .unwrap()
                .sample(5 - 1)
                .is_none()
        );
    }

    /// Old entries that can no longer answer a `frames_ago <= history_depth`
    /// lookup are evicted, but the boundary entry is kept so a gap query still
    /// resolves.
    #[test]
    fn evicts_entries_too_old_to_be_useful() {
        let mut store = StateStore::default();
        let id = StateId(0);
        let history_depth = 2;
        for step in 0..10 {
            store.write(CallPath::entry(), id, history_depth, step, dummy_value());
        }
        let history = store.get(CallPath::entry(), id).unwrap();
        // In step 9 with a depth of 2, the boundary is step 7. Eviction is
        // tight on both sides: step 6 (one below the boundary) IS evicted, so
        // we never keep more than needed; step 7 (the furthest-back read,
        // target 7) survives, so that read still hits after the write in 9,
        // never missing.
        assert!(history.sample(6).is_none()); // just below the boundary -> evicted
        assert_eq!(history.sample(7).unwrap().step, 7);
        assert_eq!(history.sample(8).unwrap().step, 8);
    }
}
