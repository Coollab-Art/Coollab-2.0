use crate::operations::input_pin::UntypedInputPin;
use crate::prelude::*;
use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroUsize;
use std::sync::LazyLock;

/// One value a state was given, the step that wrote it, and the seed stamp
/// it was written under.
#[derive(Debug, Clone)]
pub struct StateEntry {
    pub step: u64,
    /// Keyed, so a read of it is keyed by what it holds, whatever its type.
    pub value: KeyedData,
    /// Its seed's identity and arguments when it was written (`seed_stamp`):
    /// a read stamped otherwise sees neither it nor anything older.
    pub seed_stamp: Key,
}

/// A bounded, sparse history of one state's values, in ascending step order:
/// a step that left the value unchanged leaves no entry, so a lookup returns
/// the newest entry at or before its step.
#[derive(Debug, Clone)]
pub struct StateHistory {
    entries: Vec<StateEntry>,
    /// What a read lent to the state's write this step (`lend_state`).
    lent: Lent,
    /// The run its newest entries were written in (`run_seen`).
    run: Key,
    /// The seed stamp of that run, `None` before its first write: kept apart
    /// from the entries, which a lent one leaves.
    seed_stamp: Option<Key>,
}

impl Default for StateHistory {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            lent: Lent::Nothing,
            run: *RUN_BEFORE_ANY,
            seed_stamp: None,
        }
    }
}

/// The run of a state never written.
static RUN_BEFORE_ANY: LazyLock<Key> = LazyLock::new(|| Key::of(&"a state never written"));

/// The run of its state a read stamped `seed_stamp` sees in `history`: the
/// one its newest entries were written in, under this stamp, or else the one
/// the state's next write starts - seeding it again, or for the first time
/// since it was forgotten. Never one an earlier run had, though the stamp
/// goes back to its own. What the outputs derived from the state
/// carry as their lineage (`Lineage`).
pub(crate) fn run_seen(history: Option<&StateHistory>, seed_stamp: Key) -> Key {
    match history {
        Some(history) => history.run_seen(seed_stamp),
        None => StateHistory::default().run_seen(seed_stamp),
    }
}

/// What became of the entry a read lent to its state's write.
#[derive(Debug, Clone, Default)]
enum Lent {
    /// Nothing lent, or the write landed.
    #[default]
    Nothing,
    /// Kept aside until the reader takes it (`release_lent`), the write lands,
    /// or the step ends without either (`return_lent`).
    Kept(Box<StateEntry>),
    /// Taken by the reader, which holds it alone: lost if the write never
    /// lands.
    Released,
}

/// Whether the entry a read lent came back at the end of its step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LentReturn {
    /// Nothing was lent, the write landed, or the entry is back in the
    /// history.
    Settled,
    /// Its reader took it and the write never landed: the state lost its
    /// newest entry.
    Lost,
}

/// Which half of its function an op is in: the step half feeds what changes
/// the state (`FunctionAnalysis::reachable_in_step_half`), the output half
/// only reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FunctionHalf {
    Step,
    Output,
}

/// Why a state read misses, and outputs its state's seed instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum StateMiss {
    /// `steps_ago` is below the nearest step its half reads: 1 in the step
    /// half, whose step has not written yet, 0 in the output half.
    NotInThePast,
    /// Further back than the `depth` steps the state keeps.
    TooFarBack { depth: NonZeroUsize },
    /// Nothing was written that far back since the state was seeded with
    /// the arguments its seed has now.
    NotWrittenYet,
}

/// What a state read asks of its state's history.
#[derive(Debug, Clone, Copy)]
pub(crate) struct StateSample {
    /// The step the read runs in.
    pub step: u64,
    pub steps_ago: i64,
    pub depth: NonZeroUsize,
    /// The seed's identity and arguments now (`seed_stamp`).
    pub seed_stamp: Key,
    pub half: FunctionHalf,
}

/// The entry a read sees in `history`: what a state read outputs, and what
/// the key pass keys it by. A read beyond the depth misses even while an
/// entry is still kept, so a read keyed before this step's write and run
/// after it agree. Only the entries written since the last one under other
/// seed arguments are seen: the seed's arguments changing re-seeds the
/// state, and the entries written under the old ones age out by depth.
pub(crate) fn sample_state(
    history: Option<&StateHistory>,
    sample: StateSample,
) -> std::result::Result<&StateEntry, StateMiss> {
    let nearest = match sample.half {
        FunctionHalf::Step => 1,
        FunctionHalf::Output => 0,
    };
    let Some(ago) = u64::try_from(sample.steps_ago)
        .ok()
        .filter(|&ago| ago >= nearest)
    else {
        return Err(StateMiss::NotInThePast);
    };
    if ago > sample.depth.get() as u64 {
        return Err(StateMiss::TooFarBack {
            depth: sample.depth,
        });
    }
    history
        .zip(sample.step.checked_sub(ago))
        .and_then(|(history, target)| history.sample(target, sample.seed_stamp))
        .ok_or(StateMiss::NotWrittenYet)
}

/// What `sample_state` samples in `history`, taken out of it with every older
/// entry, for the read lending it (`lends_its_entry`). The history keeps it
/// aside until the update reading it takes it, so a step failing before then
/// puts it back (`return_lent`). Nothing else may sample what it takes.
pub(crate) fn lend_state(
    history: Option<&mut StateHistory>,
    sample: StateSample,
) -> std::result::Result<StateEntry, StateMiss> {
    let target = {
        let entry = sample_state(history.as_deref(), sample)?;
        entry.step
    };
    let history = history.ok_or(StateMiss::NotWrittenYet)?;
    let position = (history.entries.iter())
        .rposition(|entry| entry.step == target)
        .ok_or(StateMiss::NotWrittenYet)?;
    let lent = history
        .entries
        .drain(..=position)
        .next_back()
        .ok_or(StateMiss::NotWrittenYet)?;
    history.lent = Lent::Kept(Box::new(lent.clone()));
    Ok(lent)
}

/// The key of a seed's arguments, from their keys in order: what a state's
/// write stamps its entry with, and what its reads compare it to.
pub(crate) fn seed_arguments_key(
    argument_keys: impl IntoIterator<Item = Result<Key>>,
) -> Result<Key> {
    let keys = argument_keys.into_iter().collect::<Result<Vec<Key>>>()?;
    Ok(Key::of(&keys))
}

/// What a state's write stamps its entry with, and what its reads compare it
/// to: the identity of its seed (`SeedIdentities`), so an
/// edit of what seeds it seeds it again, and the `seed_arguments_key` of
/// the `seed_arguments` pins of the read or the write, each keyed by
/// `input_key`. One expression for both, so they agree.
pub(crate) fn seed_stamp(
    seed_identity: Key,
    seed_arguments: &[UntypedInputPin],
    input_key: impl Fn(Operand) -> Result<Key>,
) -> Result<Key> {
    let arguments = seed_arguments_key(seed_arguments.iter().map(|pin| input_key(pin.from)))?;
    Ok(Key::of(&(seed_identity, arguments)))
}

/// The identity of each of a function's states' seeds: the content of its
/// seed, and of the seeds of the states seeded together with it
/// (`StateDeclaration::seeded_together_with`) - what `seed_stamp` takes.
#[derive(Debug)]
pub(crate) struct SeedIdentities(pub BTreeMap<StateId, Key>);

impl SeedIdentities {
    /// The identity of the seed of the state `id`.
    pub(crate) fn of(&self, id: StateId) -> Result<Key> {
        (self.0.get(&id).copied())
            .with_internal_context(|| format!("the function declares no state {id:?}"))
    }
}

impl StateHistory {
    /// Append `entry`, then evict entries too old to ever answer a
    /// `steps_ago <= history_depth` lookup.
    fn write(&mut self, history_depth: NonZeroUsize, entry: StateEntry) {
        let step = entry.step;
        self.run = self.run_seen(entry.seed_stamp);
        self.seed_stamp = Some(entry.seed_stamp);
        self.lent = Lent::Nothing;
        self.entries.push(entry);
        self.trim_to_depth(history_depth, step);
    }

    /// Keeps `history_depth` steps of the past, as seen from step `step`.
    fn trim_to_depth(&mut self, history_depth: NonZeroUsize, step: u64) {
        // Future lookups query `target` in `[step - history_depth, step]`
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

    /// The newest entry at or before `target`, an absolute step, among those
    /// written since the last one stamped otherwise than `seed_stamp`. `None` when
    /// nothing was written that far back since, or `target` predates
    /// everything still kept.
    fn sample(&self, target: u64, seed_stamp: Key) -> Option<&StateEntry> {
        self.entries
            .iter()
            .rev()
            .take_while(|entry| entry.seed_stamp == seed_stamp)
            .find(|entry| entry.step <= target)
    }

    /// `run_seen`.
    fn run_seen(&self, seed_stamp: Key) -> Key {
        match self.seed_stamp {
            Some(current) if current == seed_stamp => self.run,
            Some(_) | None => Key::of(&(self.run, seed_stamp)),
        }
    }

    /// Forgets every entry, the lent one too: its next write starts another
    /// run.
    fn forget(&mut self) {
        let run = Key::of(&(self.run, "forgotten"));
        *self = Self {
            run,
            ..Self::default()
        };
    }

    /// Forgets the entry it lent, which the update reading it now holds
    /// alone, to write it in place.
    pub(crate) fn release_lent(&mut self) {
        if let Lent::Kept(_) = self.lent {
            self.lent = Lent::Released;
        }
    }

    /// At the end of a step, puts back the entry it lent, still there: the
    /// step failed, or waits, before the update reading it ran. Says whether
    /// it was lost instead: taken by its reader, never written.
    pub(crate) fn return_lent(&mut self) -> LentReturn {
        match std::mem::take(&mut self.lent) {
            Lent::Nothing => LentReturn::Settled,
            // Nothing newer is left: it was the newest entry when lent, and a
            // write of this step would have dropped it.
            Lent::Kept(lent) => {
                self.entries.push(*lent);
                LentReturn::Settled
            }
            Lent::Released => LentReturn::Lost,
        }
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
#[derive(Debug, Clone, Default)]
pub struct StateStore {
    histories: HashMap<CallPath, HashMap<StateId, StateHistory>>,
}

impl StateStore {
    /// Record `entry` as one of `id`'s values, keeping `history_depth` steps
    /// of its past.
    pub fn write(
        &mut self,
        path: &CallPath,
        id: StateId,
        history_depth: NonZeroUsize,
        entry: StateEntry,
    ) {
        self.histories
            .entry(path.clone())
            .or_default()
            .entry(id)
            .or_default()
            .write(history_depth, entry);
    }

    pub fn history(&self, path: &CallPath, id: StateId) -> Option<&StateHistory> {
        self.histories.get(path)?.get(&id)
    }

    pub(crate) fn history_mut(
        &mut self,
        path: &CallPath,
        id: StateId,
    ) -> Option<&mut StateHistory> {
        self.histories.get_mut(path)?.get_mut(&id)
    }

    /// The run each state's newest entries were written in, sorted: a
    /// seeding again changes its state's.
    pub(crate) fn runs(&self) -> Vec<Key> {
        let mut runs: Vec<Key> = (self.histories.values())
            .flat_map(HashMap::values)
            .map(|history| history.run)
            .collect();
        runs.sort();
        runs
    }

    /// Forgets every state of the call at `path`, as a restart would: each
    /// is seeded again at its next read, in another run. The calls under it
    /// keep theirs.
    pub(crate) fn forget_call(&mut self, path: &CallPath) {
        for history in self
            .histories
            .get_mut(path)
            .into_iter()
            .flat_map(HashMap::values_mut)
        {
            history.forget();
        }
    }

    /// Forgets every state of the call at `path` and of the calls under it.
    pub(crate) fn forget_calls_within(&mut self, path: &CallPath) {
        for history in (self.histories.iter_mut())
            .filter(|(call, _)| call.is_within(path))
            .flat_map(|(_, histories)| histories.values_mut())
        {
            history.forget();
        }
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

    /// The key of a state's seed arguments when its seed takes none: most
    /// tests'.
    fn no_seed_arguments() -> Key {
        seed_arguments_key(std::iter::empty()).unwrap()
    }

    fn entry(step: u64) -> StateEntry {
        seeded_entry(step, no_seed_arguments())
    }

    fn seeded_entry(step: u64, seed_stamp: Key) -> StateEntry {
        StateEntry {
            step,
            // Any data is enough: these tests never touch the GPU.
            value: KeyedData {
                key: Key::of(&step),
                data: Data::Value(Value::Integer(IntegerValue(0))),
            },
            seed_stamp,
        }
    }

    fn depth(steps: usize) -> NonZeroUsize {
        NonZeroUsize::new(steps).unwrap()
    }

    /// A read in `half` of step `step`, `steps_ago` back in a state `depth`
    /// deep, whose seed's arguments never change.
    fn read(step: u64, steps_ago: i64, depth: NonZeroUsize, half: FunctionHalf) -> StateSample {
        StateSample {
            step,
            steps_ago,
            depth,
            seed_stamp: no_seed_arguments(),
            half,
        }
    }

    /// A miss before anything is written, then a hit on the exact step,
    /// and the "largest step <= target" rule across a gap.
    #[test]
    fn sparse_lookup_picks_largest_not_newer_than_target() {
        let mut store = StateStore::default();
        let id = StateId(0);
        assert!(store.history(&CallPath::entry(), id).is_none());

        let deep = depth(100); // Deep enough that nothing is evicted during this test.
        store.write(&CallPath::entry(), id, deep, entry(1));
        // A gap: nothing written in steps 2 and 3 (value unchanged), step 4 differs.
        store.write(&CallPath::entry(), id, deep, entry(4));

        let history = store.history(&CallPath::entry(), id).unwrap();
        let sample = |target| history.sample(target, no_seed_arguments());
        assert!(sample(0).is_none()); // before any entry
        assert_eq!(sample(1).unwrap().step, 1);
        assert_eq!(sample(3).unwrap().step, 1); // largest <= 3 is step 1
        assert_eq!(sample(4).unwrap().step, 4);
        assert_eq!(sample(10).unwrap().step, 4);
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
        store.write(&CallPath::entry(), id, depth(1), entry(4));
        store.write(&CallPath::entry(), id, depth(1), entry(5));
        let history = store.history(&CallPath::entry(), id);
        // "1 step ago" from step 5 -> target 4 -> the last step, not 5. And
        // crucially the write in step 5 did NOT evict step 4 (the entry the
        // read needs) - eviction keeps everything back to `step - history_depth`.
        let one_ago = read(5, 1, depth(1), FunctionHalf::Step);
        assert_eq!(sample_state(history, one_ago).unwrap().step, 4);

        // And with only this step written (no last step yet), a 1-ago read
        // misses entirely - the current write never masquerades as "1 step ago".
        let mut store = StateStore::default();
        store.write(&CallPath::entry(), id, depth(1), entry(5));
        let history = store.history(&CallPath::entry(), id);
        assert_eq!(
            sample_state(history, one_ago).err(),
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
            store.write(&CallPath::entry(), id, depth(2), entry(step));
        }
        let history = store.history(&CallPath::entry(), id).unwrap();
        // In step 9 with a depth of 2, the boundary is step 7. Eviction is
        // tight on both sides: step 6 (one below the boundary) IS evicted, so
        // we never keep more than needed; step 7 (the furthest-back read,
        // target 7) survives, so that read still hits after the write in 9,
        // never missing.
        assert!(history.sample(6, no_seed_arguments()).is_none()); // just below the boundary -> evicted
        assert_eq!(history.sample(7, no_seed_arguments()).unwrap().step, 7);
        assert_eq!(history.sample(8, no_seed_arguments()).unwrap().step, 8);
    }

    /// A history carried over to a shallower declaration keeps no more than
    /// the new depth needs; one carried to no depth at all is dropped.
    #[test]
    fn a_history_carried_over_is_trimmed_to_its_new_depth() {
        let mut store = StateStore::default();
        let (kept, dropped) = (StateId(0), StateId(1));
        for step in 1..=5 {
            store.write(&CallPath::entry(), kept, depth(4), entry(step));
            store.write(&CallPath::entry(), dropped, depth(4), entry(step));
        }
        let store =
            StateStore::carried_over(store, |_| 5, |_, id| Ok((id == kept).then_some(depth(1))))
                .unwrap();
        assert!(store.history(&CallPath::entry(), dropped).is_none());
        let history = store.history(&CallPath::entry(), kept).unwrap();
        assert!(history.sample(3, no_seed_arguments()).is_none());
        assert_eq!(history.sample(4, no_seed_arguments()).unwrap().step, 4);
    }

    /// A read further back than the depth misses even when the entry it
    /// would land on is still kept - as the boundary entry of a sparse
    /// history is - so it does not hit before this step's write evicts that
    /// entry and miss after.
    #[test]
    fn a_read_beyond_the_depth_misses_while_its_entry_is_kept() {
        let mut store = StateStore::default();
        let id = StateId(0);
        store.write(&CallPath::entry(), id, depth(1), entry(1));
        let history = store.history(&CallPath::entry(), id);
        let read_at = |steps_ago| read(3, steps_ago, depth(1), FunctionHalf::Step);
        assert_eq!(sample_state(history, read_at(1)).unwrap().step, 1);
        assert_eq!(
            sample_state(history, read_at(2)).err(),
            Some(StateMiss::TooFarBack { depth: depth(1) })
        );
    }

    /// In the step half, 0 steps ago is what the step is about to write: a
    /// miss, though this step's entry is already there.
    #[test]
    fn a_read_of_this_step_in_the_step_half_misses() {
        let mut store = StateStore::default();
        let id = StateId(0);
        store.write(&CallPath::entry(), id, depth(1), entry(1));
        let history = store.history(&CallPath::entry(), id);
        assert_eq!(
            sample_state(history, read(1, 0, depth(1), FunctionHalf::Step)).err(),
            Some(StateMiss::NotInThePast)
        );
    }

    /// A lent entry leaves the history with every older one, so its reader
    /// holds it alone; the entries after it stay.
    #[test]
    fn a_lent_entry_leaves_the_history_with_the_older_ones() {
        let mut store = StateStore::default();
        let (path, id) = (CallPath::entry(), StateId(0));
        let deep = depth(10);
        for step in 1..=3 {
            store.write(&path, id, deep, entry(step));
        }
        let lent = lend_state(
            store.history_mut(&path, id),
            read(3, 1, deep, FunctionHalf::Step),
        );
        assert_eq!(lent.unwrap().step, 2);
        let history = store.history(&path, id);
        assert_eq!(history.and_then(StateHistory::newest).unwrap().step, 3);
        assert!(sample_state(history, read(3, 1, deep, FunctionHalf::Step)).is_err());
        assert!(lend_state(None, read(3, 1, deep, FunctionHalf::Step)).is_err());
    }

    /// The output half runs once its step wrote: 0 steps ago is the newest
    /// entry, and a negative read still misses.
    #[test]
    fn a_read_of_this_step_in_the_output_half_is_the_newest_entry() {
        let mut store = StateStore::default();
        let id = StateId(0);
        store.write(&CallPath::entry(), id, depth(1), entry(1));
        store.write(&CallPath::entry(), id, depth(1), entry(2));
        let history = store.history(&CallPath::entry(), id);
        let now = read(2, 0, depth(1), FunctionHalf::Output);
        assert_eq!(sample_state(history, now).unwrap().step, 2);
        // A step that wrote nothing leaves the newest entry standing.
        let later = read(3, 0, depth(1), FunctionHalf::Output);
        assert_eq!(sample_state(history, later).unwrap().step, 2);
        assert_eq!(
            sample_state(history, read(2, -1, depth(1), FunctionHalf::Output)).err(),
            Some(StateMiss::NotInThePast)
        );
    }

    /// Seed arguments that changed hide every entry written under the old
    /// ones - and every older one, even of the arguments now, which a
    /// re-seed in between made another past.
    #[test]
    fn entries_written_under_other_seed_arguments_are_not_seen() {
        let (first, second) = (Key::of(&1u8), Key::of(&2u8));
        let mut store = StateStore::default();
        let id = StateId(0);
        let deep = depth(10);
        store.write(&CallPath::entry(), id, deep, seeded_entry(1, first));
        store.write(&CallPath::entry(), id, deep, seeded_entry(2, first));
        let history = store.history(&CallPath::entry(), id);
        let read_with = |seed_stamp, steps_ago| StateSample {
            step: 3,
            steps_ago,
            depth: deep,
            seed_stamp,
            half: FunctionHalf::Step,
        };
        assert_eq!(sample_state(history, read_with(first, 1)).unwrap().step, 2);
        assert_eq!(
            sample_state(history, read_with(second, 1)).err(),
            Some(StateMiss::NotWrittenYet)
        );

        // Back to the first arguments after a step of the second: re-seeded,
        // steps 1 and 2 are another past.
        store.write(&CallPath::entry(), id, deep, seeded_entry(3, second));
        store.write(&CallPath::entry(), id, deep, seeded_entry(4, first));
        let history = store.history(&CallPath::entry(), id);
        let read_at = |steps_ago| StateSample {
            step: 5,
            ..read_with(first, steps_ago)
        };
        assert_eq!(sample_state(history, read_at(1)).unwrap().step, 4);
        assert_eq!(
            sample_state(history, read_at(3)).err(),
            Some(StateMiss::NotWrittenYet)
        );
    }

    /// A read seeding the state sees the run its write then starts; steps
    /// written under the same arguments stay in it, and so does a read
    /// missing for another reason. A re-seed starts another one - even back
    /// to arguments an earlier run had - and so does forgetting the state.
    #[test]
    fn a_state_starts_another_run_when_seeded_again_or_forgotten() {
        let (first, second) = (Key::of(&1u8), Key::of(&2u8));
        let (path, id) = (CallPath::entry(), StateId(0));
        let mut store = StateStore::default();
        let seen = |store: &StateStore, seed_stamp| run_seen(store.history(&path, id), seed_stamp);
        let seeding = seen(&store, first);
        store.write(&path, id, depth(1), seeded_entry(1, first));
        assert_eq!(seen(&store, first), seeding);
        store.write(&path, id, depth(1), seeded_entry(2, first));
        assert_eq!(seen(&store, first), seeding);

        let reseeding = seen(&store, second);
        assert_ne!(reseeding, seeding);
        store.write(&path, id, depth(1), seeded_entry(3, second));
        assert_eq!(seen(&store, second), reseeding);
        store.write(&path, id, depth(1), seeded_entry(4, first));
        let back = seen(&store, first);
        assert!(![seeding, reseeding].contains(&back));

        store.forget_call(&path);
        let forgotten = seen(&store, first);
        assert_ne!(forgotten, back);
        store.write(&path, id, depth(1), seeded_entry(5, first));
        assert_eq!(seen(&store, first), forgotten);
    }

    /// Lending its entry leaves the state in its run, though its history
    /// holds no entry until the write lands.
    #[test]
    fn a_lent_entry_leaves_the_state_in_its_run() {
        let (path, id) = (CallPath::entry(), StateId(0));
        let mut store = StateStore::default();
        store.write(&path, id, depth(1), entry(1));
        let run = run_seen(store.history(&path, id), no_seed_arguments());
        lend_state(
            store.history_mut(&path, id),
            read(2, 1, depth(1), FunctionHalf::Step),
        )
        .unwrap();
        assert_eq!(run_seen(store.history(&path, id), no_seed_arguments()), run);
        store.write(&path, id, depth(1), entry(2));
        assert_eq!(run_seen(store.history(&path, id), no_seed_arguments()), run);
    }
}
