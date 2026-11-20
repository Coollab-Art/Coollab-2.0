//! The values a simulation's module reads that are not in its code: each the
//! entry of a key, its declaration and its current value, which compiled
//! code reads through `Operand::Stored` and its owner changes through
//! [`ValueStore::set`], the one write path. A write is queued and applied at
//! the start of the next step, so a step and the renders after it read the
//! same values. An entry's key in the cache is its value's content hash,
//! computed once when written: equal values read in two simulations key
//! alike, and the cache store is shared (`219-Cache Store.md`).
//!
//! The authored tables (`tables.rs`) stay beside it, with the same idea of a
//! key computed once at each write: a table is no `Value` a slot declares,
//! and hashing a whole table at every cell edit would cost what its
//! process-unique version avoids.

use crate::graph::Key;
use crate::node_id::NodeId;
use crate::operations::Module;
use crate::operations::prelude::DataType;
use crate::scene_id::SceneId;
use slots::SlotPath;
use slots::prelude::{Value, ValueMetadata, ValueRef};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use utils::{Result, internal_error};
use web_time::Instant;

/// Which entry of a value store: what a compiled read names, and what a
/// write names. Each kind decides how long an entry lives and where it is
/// shown; the entries are alike.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum ValueKey {
    /// The value of the input `slot` of the UiNode `node` of the graph scene
    /// `scene` while nothing is wired into it: one per placement, which a
    /// recompile, a save, a move or a rename keep, and a copy changes (a new
    /// `node`). Two placements of `scene` elsewhere share it: it belongs to
    /// the scene's definition.
    UnwiredNodeInput {
        scene: SceneId,
        node: NodeId,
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

/// The app's own values, which its own controls show: none yet (the root
/// clock's speed and pause come with its settings, `TODO(Time)`).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
pub enum BuiltInValue {}

impl fmt::Display for ValueKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ValueKey::UnwiredNodeInput { scene, node, slot } => {
                write!(
                    formatter,
                    "'{slot}' of the UiNode {node} in the scene {scene}"
                )
            }
            ValueKey::Shared(id) => write!(formatter, "the shared value {id}"),
            ValueKey::BuiltIn(value) => match *value {},
        }
    }
}

/// Who wrote a value: what a write says of itself, never what it holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::Display)]
pub enum Origin {
    /// The document: an edit, a teammate's, an undo, a load.
    Document,
    /// A MIDI controller, through its mappings (`midi.rs`).
    Midi,
    /// A test giving the value it renders with.
    Test,
}

/// What an entry is: the type of the values it holds, its label, the value
/// it holds until written, and how a UI edits it.
#[derive(Debug, Clone, PartialEq)]
pub struct EntryDeclaration {
    pub data_type: DataType,
    pub label: String,
    pub default: Value,
    // TODO(Slots) `EditingSpec` replaces it, which holds no default of its
    // own (step 7 of the slots plan): until then, its default is `default`.
    pub editing_spec: ValueMetadata,
}

impl EntryDeclaration {
    /// Whether the entry may hold `value`: one of the kind its editing spec
    /// edits.
    // TODO(Slots) `SlotType::accepts`, once the declaration holds the slot's
    // type rather than its editing spec's kind.
    pub fn accepts(&self, value: &Value) -> bool {
        self.editing_spec.variant_name() == ValueRef::from(value).variant_name()
    }
}

/// A value a function reads from its simulation's store, through
/// `Operand::Stored`, and what it declares of it: what seeds the store at
/// instantiation (`Module::stored_reads`).
#[derive(Debug, Clone, PartialEq)]
pub struct StoredRead {
    pub key: ValueKey,
    pub declaration: EntryDeclaration,
}

/// A simulation's values, by key, the writes waiting for its next step, and
/// the last writes its steps applied.
#[derive(Debug, Default)]
pub struct ValueStore {
    entries: BTreeMap<ValueKey, Entry>,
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
    pub origin: Origin,
    pub applied_at: Instant,
}

/// Enough to follow a drag or a fader, little enough to cost nothing.
const APPLIED_WRITES_KEPT: usize = 256;

#[derive(Debug)]
struct Entry {
    declaration: EntryDeclaration,
    value: Value,
    /// `value`'s content hash.
    content: Key,
    /// Who last wrote `value`; `None` while it is its default.
    written_by: Option<Origin>,
}

#[derive(Debug)]
struct Write {
    key: ValueKey,
    value: Value,
    content: Key,
    origin: Origin,
}

impl ValueStore {
    /// An entry for each value `module` reads, at its default: what a
    /// simulation of `module` starts with.
    pub fn seeded(module: &Module) -> Result<Self> {
        let mut entries = BTreeMap::new();
        for read in module.stored_reads()? {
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
                    content: Key::of(&value),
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
    /// changes it again. An internal error when no read of the module
    /// declares `key`, or when its entry takes another kind of value: the
    /// writer's mistake, refused before anything changes.
    pub fn set(&mut self, key: ValueKey, value: Value, origin: Origin) -> Result<()> {
        let Some(entry) = self.entries.get(&key) else {
            return Err(internal_error!("no compiled read declares the value {key}"));
        };
        if !entry.declaration.accepts(&value) {
            return Err(internal_error!(
                "the value {key} takes a {}, not a {}",
                entry.declaration.editing_spec.variant_name(),
                ValueRef::from(&value).variant_name()
            ));
        }
        self.queued.push(Write {
            key,
            content: Key::of(&value),
            value,
            origin,
        });
        Ok(())
    }

    /// Applies the queued writes, in order, but those changing nothing,
    /// recording each: how many changed a value.
    pub(crate) fn apply_queued_writes(&mut self) -> usize {
        let mut applied = 0;
        let applied_at = Instant::now();
        for write in std::mem::take(&mut self.queued) {
            // Its entry exists: `set` checked it, and no entry leaves a store.
            let Some(entry) = self.entries.get_mut(&write.key) else {
                continue;
            };
            if entry.content == write.content {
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
            entry.content = write.content;
            entry.written_by = Some(write.origin);
            applied += 1;
        }
        applied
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

    /// Who wrote the value `key` holds; `None` while it is its default, or
    /// when no read declares it.
    pub fn written_by(&self, key: &ValueKey) -> Option<Origin> {
        self.entries.get(key).and_then(|entry| entry.written_by)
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
        Ok((&entry.value, entry.content))
    }

    /// Takes from `previous` - the store of the simulation this one's
    /// replaces - the values written into the entries both declare, its
    /// queued writes applied first, where this store's entry accepts them: a
    /// recompile keeps what was set. The others stay at their defaults, which
    /// this store's declarations give: a default changed by the recompile is
    /// the new one.
    pub(crate) fn take_values_from(&mut self, mut previous: ValueStore) {
        previous.apply_queued_writes();
        self.applied = std::mem::take(&mut previous.applied);
        for (key, entry) in &mut self.entries {
            if let Some(kept) = previous.entries.remove(key)
                && kept.written_by.is_some()
                && entry.declaration.accepts(&kept.value)
            {
                entry.value = kept.value;
                entry.content = kept.content;
                entry.written_by = kept.written_by;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::prelude::*;
    use slots::SlotId;
    use slots::prelude::{NumberMetadata, NumberValue, TextMetadata, TextValue};

    fn key(slot: &str) -> ValueKey {
        ValueKey::UnwiredNodeInput {
            scene: SceneId::from_raw(1),
            node: NodeId::new(2, 3),
            slot: SlotPath::of_slot(SlotId::new(slot).unwrap()),
        }
    }

    fn number(value: f64) -> Value {
        Value::Number(NumberValue(value))
    }

    /// A store declaring the number `amount`, at 0.
    fn store() -> ValueStore {
        seeded_with(ValueMetadata::Number(NumberMetadata::default()))
    }

    /// A store declaring `amount`, edited as `editing_spec` says, at its
    /// default.
    fn seeded_with(editing_spec: ValueMetadata) -> ValueStore {
        let default = editing_spec.default_value();
        let entry = Function {
            stored_reads: vec![StoredRead {
                key: key("amount"),
                declaration: EntryDeclaration {
                    data_type: DataType::of_value(&default),
                    label: "Amount".to_owned(),
                    default,
                    editing_spec,
                },
            }],
            ..Function::default()
        };
        let module = ModuleBuilder::new().finish(entry).unwrap();
        ValueStore::seeded(&module).unwrap()
    }

    fn content(store: &ValueStore) -> Key {
        store.read(&key("amount")).unwrap().1
    }

    #[test]
    fn a_write_waits_for_the_next_step() {
        let mut store = store();
        store.set(key("amount"), number(0.5), Origin::Test).unwrap();
        assert_eq!(store.value(&key("amount")), Some(&number(0.0)));
        store.apply_queued_writes();
        assert_eq!(store.value(&key("amount")), Some(&number(0.5)));
        assert_eq!(store.written_by(&key("amount")), Some(Origin::Test));
    }

    #[test]
    fn writes_apply_in_order_and_an_unchanged_one_is_dropped() {
        let mut store = store();
        for value in [0.25, 0.75, 0.75] {
            store
                .set(key("amount"), number(value), Origin::Document)
                .unwrap();
        }
        assert_eq!(store.apply_queued_writes(), 2);
        assert_eq!(store.value(&key("amount")), Some(&number(0.75)));
        store
            .set(key("amount"), number(0.75), Origin::Document)
            .unwrap();
        assert_eq!(store.apply_queued_writes(), 0);
    }

    /// What changed is recorded, the last writes only; a recompile keeps
    /// them.
    #[test]
    fn the_applied_writes_are_recorded_and_bounded() {
        let mut store = store();
        for value in [0.25, 0.25, 0.75] {
            store
                .set(key("amount"), number(value), Origin::Midi)
                .unwrap();
        }
        store.apply_queued_writes();
        let recorded: Vec<&Value> = store.applied_writes().map(|write| &write.value).collect();
        assert_eq!(recorded, [&number(0.25), &number(0.75)]);
        assert!(
            store
                .applied_writes()
                .all(|write| write.origin == Origin::Midi)
        );

        for step in 0..APPLIED_WRITES_KEPT {
            store
                .set(key("amount"), number(step as f64 + 1.0), Origin::Document)
                .unwrap();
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

    #[test]
    fn a_value_of_the_wrong_type_or_an_undeclared_key_is_refused() {
        let mut store = store();
        let text = Value::Text(TextValue("one".to_owned()));
        assert!(store.set(key("amount"), text, Origin::Test).is_err());
        assert!(store.set(key("other"), number(1.0), Origin::Test).is_err());
        assert_eq!(store.apply_queued_writes(), 0);
    }

    #[test]
    fn a_read_is_keyed_by_its_value_alone() {
        let mut first = store();
        let mut second = store();
        let at_default = content(&first);
        first.set(key("amount"), number(0.0), Origin::Test).unwrap();
        first.apply_queued_writes();
        assert_eq!(content(&first), at_default);
        for store in [&mut first, &mut second] {
            store.set(key("amount"), number(0.5), Origin::Test).unwrap();
            store.apply_queued_writes();
        }
        assert_ne!(content(&first), at_default);
        assert_eq!(content(&first), content(&second));
    }

    #[test]
    fn a_store_takes_the_values_it_still_declares_alike() {
        let mut previous = store();
        previous
            .set(key("amount"), number(0.5), Origin::Test)
            .unwrap();
        let mut next = store();
        next.take_values_from(previous);
        assert_eq!(next.value(&key("amount")), Some(&number(0.5)));

        // Never written: the new declaration's default wins.
        let mut redefaulted = seeded_with(ValueMetadata::Number(NumberMetadata {
            default: 0.25,
            ..NumberMetadata::default()
        }));
        redefaulted.take_values_from(store());
        assert_eq!(redefaulted.value(&key("amount")), Some(&number(0.25)));

        // Its entry now takes text: the number stays behind.
        let mut previous = store();
        previous
            .set(key("amount"), number(0.5), Origin::Test)
            .unwrap();
        let mut retyped = seeded_with(ValueMetadata::Text(TextMetadata::default()));
        retyped.take_values_from(previous);
        assert!(matches!(
            retyped.value(&key("amount")),
            Some(Value::Text(_))
        ));
    }
}
