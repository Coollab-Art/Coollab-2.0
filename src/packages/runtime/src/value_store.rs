//! The values a simulation's executable reads that are not in its code: each the
//! entry of a key, its declaration and its current value, which compiled
//! code reads through `Operand::Stored` and its owner changes through
//! [`ValueStore::set`], the one write path. An entry's key in the cache is
//! its value's content hash, computed once when written: equal values read
//! in two simulations key alike, and the cache store is shared
//! (`219-Cache Store.md`). See `269-Value Store.md`.

use crate::authored_id::AuthoredId;
use crate::graph::Key;
use crate::operations::Executable;
use crate::operations::prelude::DataType;
use crate::scene_id::SceneId;
use slots::prelude::{EventValue, Value};
use slots::{Dimension, InputSlot, SlotPath};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use utils::{OptionExt, Result, internal_error};
use web_time::Instant;

/// Which entry of a value store: what a compiled read names, and what a
/// write names. Each kind decides how long an entry lives and where it is
/// shown; the entries are alike.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum ValueKey {
    /// The value of the input `slot` of `of`, what the user authored in the scene `scene` (a
    /// UiNode, a scene placement), while nothing is wired into it: one per placement, which a
    /// recompile, a save, a move or a rename keep, and a copy changes (a new `of`). Two
    /// placements of `scene` elsewhere share it: it belongs to the scene's definition.
    AuthoredValue {
        scene: SceneId,
        of: AuthoredId,
        slot: SlotPath,
    },
    /// A value the user names and several scenes read. None yet.
    Shared(SharedValueId),
    /// One of the app's own. None yet.
    BuiltIn(BuiltInValue),
}

utils::hex_id!(
    /// Identifies a shared value for as long as it exists.
    SharedValueId,
    "shared value"
);

/// The app's own values, which its own controls show: none yet. A preview's
/// speed and pause are its clock's, not values a graph reads.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum BuiltInValue {}

impl fmt::Display for ValueKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValueKey::AuthoredValue { scene, of, slot } => {
                write!(formatter, "'{slot}' of {of} in the scene {scene}")
            }
            ValueKey::Shared(id) => write!(formatter, "the shared value {id}"),
            ValueKey::BuiltIn(value) => match *value {},
        }
    }
}

/// Who wrote a value: what a write says of itself, never what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::Display)]
pub enum WriteOrigin {
    /// The document: an edit, a teammate's, an undo, a load.
    Document,
    /// A test giving the value it renders with.
    Test,
    /// A control of the app's own, outside the document.
    Ui,
}

/// What an entry is: the type of the values it holds, its label and the
/// value it holds until written. Not how a UI edits it: the Player reads a
/// store, and edits nothing.
#[derive(Debug, Clone, PartialEq, Hash)]
pub struct EntryDeclaration {
    pub data_type: DataType,
    pub label: String,
    pub default: Value,
}

impl EntryDeclaration {
    /// The entry holding the value set on `slot`, labelled `label`, holding the slot's default
    /// until written. An internal error for a slot of no default.
    pub fn of_slot(slot: &InputSlot, label: String) -> Result<Self> {
        let default =
            (slot.fields(Dimension::default()).default.clone()).with_internal_context(|| {
                format!(
                    "the input '{}' holding a value has no default",
                    slot.contract.id
                )
            })?;
        Ok(Self {
            data_type: DataType::Slot(slot.contract.slot_type()),
            label,
            default,
        })
    }

    /// Whether the entry may hold `value`: one exactly of its type
    /// ([`DataType::holds`]), as a pin asks of a value set on it.
    pub fn accepts(&self, value: &Value) -> bool {
        self.data_type.holds(value)
    }
}

/// A value a function reads from its simulation's store, through
/// `Operand::Stored`, and what it declares of it: what seeds the store at
/// instantiation (`Executable::stored_reads`).
#[derive(Debug, Clone, PartialEq, Hash)]
pub struct StoredRead {
    pub key: ValueKey,
    pub declaration: EntryDeclaration,
}

/// What became of a [`ValueStore::set`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum SetOutcome {
    /// Applied at the next step, unless a later write replaces it.
    Queued,
    /// Dropped: an untriggered Event, which writes nothing.
    Ignored,
    /// Dropped: the entry takes another type than the value's, which a
    /// writer whose idea of the entry predates a recompile sees until the
    /// compile under way declares it anew.
    TypeChanged,
}

/// A simulation's values, by key, the writes waiting for its next step, and
/// the last writes its steps applied.
#[derive(Debug, Clone, Default)]
pub struct ValueStore {
    entries: BTreeMap<ValueKey, Entry>,
    /// At most one per key, the last written, in the order of their writes.
    queued: Vec<Write>,
    /// The last [`APPLIED_WRITES_KEPT`] applied, oldest first.
    applied: VecDeque<AppliedWrite>,
}

/// A write a step applied, changing its entry's value: what a "value
/// changes" view lists.
#[derive(Debug, Clone)]
pub struct AppliedWrite {
    pub key: ValueKey,
    pub value: Value,
    pub origin: WriteOrigin,
    pub applied_at: Instant,
}

/// Enough to follow a drag or a fader, little enough to cost nothing.
const APPLIED_WRITES_KEPT: usize = 256;

#[derive(Debug, Clone)]
struct Entry {
    declaration: EntryDeclaration,
    value: Value,
    content_hash: Key,
    /// Who last wrote `value`; `None` while it is its default.
    written_by: Option<WriteOrigin>,
}

#[derive(Debug, Clone)]
struct Write {
    key: ValueKey,
    value: Value,
    content_hash: Key,
    origin: WriteOrigin,
}

impl ValueStore {
    /// An entry for each value `executable` reads, at its default: what a
    /// simulation of `executable` starts with.
    pub fn seeded(executable: &Executable) -> Result<Self> {
        let mut entries = BTreeMap::new();
        for read in executable.stored_reads()? {
            if !read.declaration.accepts(&read.declaration.default) {
                return Err(internal_error!(
                    "the value {} is declared at a default of another type than it takes: {:?}",
                    read.key,
                    read.declaration
                ));
            }
            let value = read.declaration.default.clone();
            entries.insert(
                read.key.clone(),
                Entry {
                    content_hash: Key::of(&value),
                    value,
                    declaration: read.declaration.clone(),
                    written_by: None,
                },
            );
        }
        Ok(Self {
            entries,
            ..Self::default()
        })
    }

    /// `key` holds `value` from the next step on, unless a later write
    /// replaces it, so a step and the renders after it read the same values.
    /// An Event holds a trigger for that one step; an untriggered one writes
    /// nothing, so it never cancels a trigger queued before it. An internal
    /// error when no read of the executable declares `key`: the writer's
    /// mistake, refused before anything changes.
    pub fn set(&mut self, key: ValueKey, value: Value, origin: WriteOrigin) -> Result<SetOutcome> {
        let Some(entry) = self.entries.get(&key) else {
            return Err(internal_error!("no compiled read declares the value {key}"));
        };
        if !entry.declaration.accepts(&value) {
            return Ok(SetOutcome::TypeChanged);
        }
        // Nothing happened: the editor writing every value again at each
        // edit, an Event's untriggered default among them, keeps a click's
        // trigger.
        if let Value::Event(event) = &value
            && !event.triggered()
        {
            return Ok(SetOutcome::Ignored);
        }
        let is_trigger = matches!(value, Value::Event(_));
        let content_hash = Key::of(&value);
        // Only the last write before a step is ever read.
        let replaced = self.queued.iter().position(|queued| queued.key == key);
        // A writer writing every value again (the editor, at each edit)
        // queues only those that change; a trigger always counts, the step
        // ending the one held before applying it.
        if replaced.is_none() && entry.content_hash == content_hash && !is_trigger {
            return Ok(SetOutcome::Queued);
        }
        if let Some(replaced) = replaced {
            self.queued.remove(replaced);
        }
        self.queued.push(Write {
            key,
            content_hash,
            value,
            origin,
        });
        Ok(SetOutcome::Queued)
    }

    /// What a write to `key` would start from: the last one queued, else the
    /// value it holds. `None` when no read declares it.
    pub fn pending_or_current(&self, key: &ValueKey) -> Option<&Value> {
        self.queued
            .iter()
            .find(|queued| queued.key == *key)
            .map(|queued| &queued.value)
            .or_else(|| self.value(key))
    }

    /// At the start of a step: ends the events the last step triggered, then
    /// applies the queued writes in order, skipping those that change
    /// nothing, and records each one applied.
    pub(crate) fn apply_queued_writes(&mut self) {
        for entry in self.entries.values_mut() {
            if let Value::Event(event) = &entry.value
                && event.triggered()
            {
                entry.value = Value::Event(EventValue::default());
                entry.content_hash = Key::of(&entry.value);
            }
        }
        let queued = std::mem::take(&mut self.queued);
        self.apply(queued);
    }

    /// Between two steps: applies the queued writes but the triggers, which wait for the next
    /// step, as do the events the last step triggered - an event is a step's.
    pub(crate) fn apply_queued_writes_but_triggers(&mut self) {
        let (triggers, others) = std::mem::take(&mut self.queued)
            .into_iter()
            .partition(|write| matches!(write.value, Value::Event(_)));
        self.queued = triggers;
        self.apply(others);
    }

    /// Applies `writes` in order, skipping those that change nothing, and records each one
    /// applied.
    fn apply(&mut self, writes: Vec<Write>) {
        let applied_at = Instant::now();
        for write in writes {
            // Its entry exists: `set` checked it, and no entry leaves a store.
            let Some(entry) = self.entries.get_mut(&write.key) else {
                continue;
            };
            if entry.content_hash == write.content_hash {
                continue;
            }
            if self.applied.len() == APPLIED_WRITES_KEPT {
                self.applied.pop_front();
            }
            self.applied.push_back(AppliedWrite {
                key: write.key,
                value: write.value.clone(),
                origin: write.origin,
                applied_at,
            });
            entry.value = write.value;
            entry.content_hash = write.content_hash;
            entry.written_by = Some(write.origin);
        }
    }

    /// The last writes its steps applied, oldest first, whichever entry they
    /// changed: a recompile keeps them.
    pub fn applied_writes(&self) -> impl DoubleEndedIterator<Item = &AppliedWrite> {
        self.applied.iter()
    }

    /// The value `key` holds, as the last step read it; `None` when no read
    /// declares it.
    pub fn value(&self, key: &ValueKey) -> Option<&Value> {
        self.entries.get(key).map(|entry| &entry.value)
    }

    pub fn declaration(&self, key: &ValueKey) -> Option<&EntryDeclaration> {
        self.entries.get(key).map(|entry| &entry.declaration)
    }

    /// Every key a read declares, in order.
    pub fn keys(&self) -> impl Iterator<Item = &ValueKey> {
        self.entries.keys()
    }

    /// The value `key` holds and its content hash: what a compiled read
    /// resolves and keys by. An internal error when no read declares it,
    /// which instantiation guarantees.
    pub(crate) fn read(&self, key: &ValueKey) -> Result<(&Value, Key)> {
        let entry = self.entries.get(key).ok_or_else(|| {
            internal_error!("the value {key} is read, but its simulation's store has no entry")
        })?;
        Ok((&entry.value, entry.content_hash))
    }

    /// Takes from `previous` - the store of the simulation this one's
    /// replaces - the values written into the entries both declare, and the
    /// writes still queued for them, where this store's entry accepts them:
    /// a recompile keeps what was set, and a trigger not yet applied. The
    /// others stay at their defaults, which this store's declarations give:
    /// a default changed by the recompile is the new one.
    pub(crate) fn take_values_from(&mut self, previous: ValueStore) {
        let ValueStore {
            mut entries,
            queued,
            applied,
        } = previous;
        self.applied = applied;
        for (key, entry) in &mut self.entries {
            if let Some(kept) = entries.remove(key)
                && kept.written_by.is_some()
                && entry.declaration.accepts(&kept.value)
            {
                entry.value = kept.value;
                entry.content_hash = kept.content_hash;
                entry.written_by = kept.written_by;
            }
        }
        self.queued = queued
            .into_iter()
            .filter(|write| {
                self.entries
                    .get(&write.key)
                    .is_some_and(|entry| entry.declaration.accepts(&write.value))
            })
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::prelude::*;
    use slots::SlotId;
    use slots::prelude::{NumberValue, TextValue};

    fn key(slot: &str) -> ValueKey {
        ValueKey::AuthoredValue {
            scene: SceneId::from_raw(1),
            of: AuthoredId::new(2, 3),
            slot: SlotPath::of_slot(SlotId::new(slot).unwrap()),
        }
    }

    fn number(value: f64) -> Value {
        Value::Number(NumberValue(value))
    }

    /// A store declaring the number `amount`, at 0.
    fn store() -> ValueStore {
        seeded_with(number(0.0))
    }

    /// A store declaring `amount`, at `default`.
    fn seeded_with(default: Value) -> ValueStore {
        let entry = DataFunctionCode {
            stored_reads: vec![StoredRead {
                key: key("amount"),
                declaration: EntryDeclaration {
                    data_type: DataType::of_value(&default),
                    label: "Amount".to_owned(),
                    default,
                },
            }],
            ..DataFunctionCode::default()
        };
        let executable = ExecutableBuilder::new().finish(entry).unwrap();
        ValueStore::seeded(&executable).unwrap()
    }

    fn set(store: &mut ValueStore, value: Value, origin: WriteOrigin) {
        assert_eq!(
            store.set(key("amount"), value, origin).unwrap(),
            SetOutcome::Queued
        );
    }

    fn content_hash(store: &ValueStore) -> Key {
        store.read(&key("amount")).unwrap().1
    }

    #[test]
    fn a_write_waits_for_the_next_step() {
        let mut store = store();
        set(&mut store, number(0.5), WriteOrigin::Test);
        assert_eq!(store.value(&key("amount")), Some(&number(0.0)));
        store.apply_queued_writes();
        assert_eq!(store.value(&key("amount")), Some(&number(0.5)));
        assert!(
            store
                .applied_writes()
                .all(|write| write.origin == WriteOrigin::Test)
        );
    }

    /// A step reads the last write alone, so only it is recorded; one
    /// changing nothing is not.
    #[test]
    fn the_last_write_before_a_step_wins() {
        let mut store = store();
        for value in [0.25, 0.75] {
            set(&mut store, number(value), WriteOrigin::Document);
        }
        store.apply_queued_writes();
        assert_eq!(store.value(&key("amount")), Some(&number(0.75)));
        assert_eq!(store.applied_writes().count(), 1);
        set(&mut store, number(0.75), WriteOrigin::Document);
        store.apply_queued_writes();
        assert_eq!(store.applied_writes().count(), 1);
    }

    /// Two faders moved in one frame: the second starts from the first.
    #[test]
    fn a_write_starts_from_the_one_queued_before_it() {
        let mut store = store();
        assert_eq!(store.pending_or_current(&key("amount")), Some(&number(0.0)));
        set(&mut store, number(0.5), WriteOrigin::Ui);
        assert_eq!(store.pending_or_current(&key("amount")), Some(&number(0.5)));
        assert_eq!(store.value(&key("amount")), Some(&number(0.0)));
    }

    /// What changed is recorded, the last writes only; a recompile keeps
    /// them.
    #[test]
    fn the_applied_writes_are_recorded_and_bounded() {
        let mut store = store();
        set(&mut store, number(0.25), WriteOrigin::Ui);
        store.apply_queued_writes();
        assert!(
            store
                .applied_writes()
                .all(|write| write.origin == WriteOrigin::Ui)
        );

        for step in 0..APPLIED_WRITES_KEPT {
            set(&mut store, number(step as f64 + 1.0), WriteOrigin::Document);
            store.apply_queued_writes();
        }
        assert_eq!(store.applied_writes().count(), APPLIED_WRITES_KEPT);
        let last = number(APPLIED_WRITES_KEPT as f64);
        assert_eq!(
            store.applied_writes().next_back().map(|write| &write.value),
            Some(&last)
        );

        let mut next = self::store();
        next.take_values_from(store);
        assert_eq!(next.applied_writes().count(), APPLIED_WRITES_KEPT);
    }

    /// A trigger holds for the one step it is applied at, and fires again
    /// at the next trigger, though it writes the same value.
    #[test]
    fn two_triggers_on_two_steps_fire_twice() {
        let mut store = seeded_with(Value::Event(EventValue::default()));
        let triggered = |store: &ValueStore| matches!(store.value(&key("amount")), Some(Value::Event(event)) if event.triggered());
        for _ in 0..2 {
            set(
                &mut store,
                Value::Event(EventValue::triggered_if(true)),
                WriteOrigin::Ui,
            );
            store.apply_queued_writes();
            assert!(triggered(&store));
            store.apply_queued_writes();
            assert!(!triggered(&store));
        }
    }

    /// A trigger written between two steps - a paused preview's - waits for the next step, and
    /// the one a step applied holds until the next step ends it.
    #[test]
    fn a_trigger_waits_for_a_step() {
        let mut store = seeded_with(Value::Event(EventValue::default()));
        let triggered = |store: &ValueStore| matches!(store.value(&key("amount")), Some(Value::Event(event)) if event.triggered());
        set(
            &mut store,
            Value::Event(EventValue::triggered_if(true)),
            WriteOrigin::Ui,
        );
        store.apply_queued_writes_but_triggers();
        assert!(!triggered(&store));
        store.apply_queued_writes();
        assert!(triggered(&store));
        store.apply_queued_writes_but_triggers();
        assert!(triggered(&store));
        store.apply_queued_writes();
        assert!(!triggered(&store));
    }

    /// The editor writes every value again at each edit, an Event's
    /// untriggered default too: a trigger queued before it still fires.
    #[test]
    fn an_untriggered_write_keeps_a_queued_trigger() {
        let mut store = seeded_with(Value::Event(EventValue::default()));
        for (event, outcome) in [(true, SetOutcome::Queued), (false, SetOutcome::Ignored)] {
            let write = Value::Event(EventValue::triggered_if(event));
            let written = store.set(key("amount"), write, WriteOrigin::Document);
            assert_eq!(written.unwrap(), outcome);
        }
        store.apply_queued_writes();
        assert!(
            matches!(store.value(&key("amount")), Some(Value::Event(event)) if event.triggered())
        );
    }

    /// A trigger queued when a recompile lands fires in the new simulation.
    #[test]
    fn a_recompile_keeps_the_writes_still_queued() {
        let mut previous = store();
        set(&mut previous, number(0.5), WriteOrigin::Ui);
        let mut next = store();
        next.take_values_from(previous);
        assert_eq!(next.value(&key("amount")), Some(&number(0.0)));
        next.apply_queued_writes();
        assert_eq!(next.value(&key("amount")), Some(&number(0.5)));
    }

    #[test]
    fn a_value_of_another_type_is_dropped_and_an_undeclared_key_refused() {
        let mut store = store();
        let text = Value::Text(TextValue("one".to_owned()));
        assert_eq!(
            store.set(key("amount"), text, WriteOrigin::Test).unwrap(),
            SetOutcome::TypeChanged
        );
        assert!(
            store
                .set(key("other"), number(1.0), WriteOrigin::Test)
                .is_err()
        );
        store.apply_queued_writes();
        assert_eq!(store.applied_writes().count(), 0);
    }

    #[test]
    fn a_read_is_keyed_by_its_value_alone() {
        let mut first = store();
        let mut second = store();
        let at_default = content_hash(&first);
        set(&mut first, number(0.0), WriteOrigin::Test);
        first.apply_queued_writes();
        assert_eq!(content_hash(&first), at_default);
        for store in [&mut first, &mut second] {
            set(store, number(0.5), WriteOrigin::Test);
            store.apply_queued_writes();
        }
        assert_ne!(content_hash(&first), at_default);
        assert_eq!(content_hash(&first), content_hash(&second));
    }

    #[test]
    fn a_store_takes_the_values_it_still_declares_alike() {
        let mut previous = store();
        set(&mut previous, number(0.5), WriteOrigin::Test);
        previous.apply_queued_writes();
        let mut next = store();
        next.take_values_from(previous);
        assert_eq!(next.value(&key("amount")), Some(&number(0.5)));

        // Never written: the new declaration's default wins.
        let mut redefaulted = seeded_with(number(0.25));
        redefaulted.take_values_from(store());
        assert_eq!(redefaulted.value(&key("amount")), Some(&number(0.25)));

        // Its entry now takes text: the number stays behind.
        let mut previous = store();
        set(&mut previous, number(0.5), WriteOrigin::Test);
        let mut retyped = seeded_with(Value::Text(TextValue(String::new())));
        retyped.take_values_from(previous);
        retyped.apply_queued_writes();
        assert!(matches!(
            retyped.value(&key("amount")),
            Some(Value::Text(_))
        ));
    }
}
