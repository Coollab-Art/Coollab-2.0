use crate::Callee;
use slots::{BoundTypes, Interface, RowSource, SlotId};
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use utils::{OptionExt, Result};

/// What a placement binds its scene's generic slots to: each generic
/// input's type (`Interface::bind`), and the scene fed to each input calling one on each row
/// (`slots::InputSlotContract::called_on_rows_of`), and what it reads at its outputs. A compiled scene is
/// compiled once per `BoundSlots`, a scene fed being part of its code.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub struct BoundSlots {
    pub types: BoundTypes,
    pub functions: BTreeMap<SlotId, BoundFunction>,
    pub outputs: OutputsAs,
}

/// What a placement reads at a scene's outputs.
#[derive(Clone, PartialEq, Eq, Hash, Debug, Default)]
pub enum OutputsAs {
    /// What it computes where it is placed.
    #[default]
    Computed,
    /// The function of these inputs each computes, in this order, which a wire into a reader of a
    /// function reads in place of its value (`slots::Interface::read_as_function_by`): they are its
    /// arguments, with no pin, whatever is bound to them; its other inputs keep theirs.
    FunctionOf(Vec<SlotId>),
}

impl OutputsAs {
    /// The inputs its scene's outputs are functions of: none where they are computed.
    pub fn arguments(&self) -> &[SlotId] {
        match self {
            OutputsAs::Computed => &[],
            OutputsAs::FunctionOf(arguments) => arguments,
        }
    }

    pub fn is_argument(&self, input: &SlotId) -> bool {
        self.arguments().contains(input)
    }
}

/// A scene fed to an input calling it on each row, ready to be called: its interface, the column
/// each of its inputs reads (`slots::InputSlotContract::verify_called_on_rows`), and its compile.
/// Told apart from another by its compile's key.
#[derive(Clone, Debug)]
pub struct BoundFunction {
    pub interface: Arc<Interface>,
    pub rows_read: BTreeMap<SlotId, RowSource>,
    callee: Callee,
    key: String,
}

impl BoundSlots {
    /// Generic inputs bound to `types`, no function picked.
    pub fn of_types(types: BoundTypes) -> Self {
        Self {
            types,
            functions: BTreeMap::new(),
            outputs: OutputsAs::Computed,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty() && self.functions.is_empty() && self.outputs == OutputsAs::Computed
    }

    /// The scene fed to the input `id`, calling it on each row.
    pub fn picked_function(&self, id: &SlotId) -> Result<&BoundFunction> {
        self.functions
            .get(id)
            .with_internal_context(|| format!("no function is picked for `{id}`"))
    }
}

impl BoundFunction {
    /// `callee`, taking and giving what `interface` says, its inputs reading the columns
    /// `rows_read` says. Errs on a callee with no key, which the compile of a scene calling it
    /// could not be shared under.
    pub fn new(
        interface: Arc<Interface>,
        rows_read: BTreeMap<SlotId, RowSource>,
        callee: Callee,
    ) -> Result<Self> {
        let key = callee
            .key()
            .with_internal_context(|| format!("{callee:?} is picked, but has no key"))?
            .to_owned();
        Ok(Self {
            interface,
            rows_read,
            callee,
            key,
        })
    }

    pub fn callee(&self) -> &Callee {
        &self.callee
    }

    /// What its compile is shared under: a scene calling it is compiled
    /// once per function it calls.
    pub fn key(&self) -> &str {
        &self.key
    }
}

impl PartialEq for BoundFunction {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for BoundFunction {}

impl Hash for BoundFunction {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.key.hash(state);
    }
}
