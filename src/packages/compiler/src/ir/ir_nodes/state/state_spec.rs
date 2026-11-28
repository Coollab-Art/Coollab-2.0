use crate::Callee;
use crate::compile::BodySignature;
use crate::data_graph::{DataGraph, ErasedDataNode};
use crate::ir::{DtnConstant, DtnStateRead, DtnStateWrite};
use crate::pin::{InputPin, OutputPin, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use slots::prelude::IntegerValue;
use std::marker::PhantomData;
use std::num::NonZeroUsize;

/// A state holding a `T`, as the DataNodes reaching it declare it: what codegen
/// collects into the function's `StateDeclaration`. Build one and hand it to
/// the state's `DtnStateRead`s and its `DtnStateWrite`, so they cannot
/// disagree. See `227-State Node.md` and `275-State Seeds.md`.
#[derive(Derivative)]
#[derivative(Debug(bound = ""), Clone(bound = ""))]
pub struct StateSpec<T: WithDataType> {
    pub id: StateId,
    /// How many steps back a read may look; a read further back shows the
    /// seed, and warns.
    pub history_depth: NonZeroUsize,
    /// The generator giving the state's value before anything was written
    /// with the seed arguments it has now - a unit of its own, compiled on its
    /// own. Signature: the seed arguments' types, one `T` out. Shared by
    /// every DataNode built from this spec, so codegen compiles it once.
    pub seed: Callee,
    /// What the seed is called with, which every read and the write of the
    /// state are wired to: their key changing re-seeds the state
    /// (`OpStateRead::seed_arguments`).
    seed_arguments: Vec<OutputPin<TypedAtConstruction>>,
    /// The other states seeded together with it
    /// (`StateDeclaration::seeded_together_with`): an edit of any of their
    /// seeds seeds them all again.
    seeded_together_with: Vec<StateId>,
    data_type: PhantomData<T>,
}

impl<T: WithDataType> StateSpec<T> {
    /// A state seeded once, by `seed`, which takes no argument.
    pub fn new(
        id: StateId,
        history_depth: NonZeroUsize,
        seed: impl ErasedDataNode + 'static,
    ) -> Self {
        Self::with_seed_arguments(id, history_depth, seed, Vec::new())
    }

    /// A state seeded by `seed`, called with `seed_arguments` - its parameters,
    /// in order - and seeded again whenever their key changes: the seed runs
    /// only then.
    pub fn with_seed_arguments(
        id: StateId,
        history_depth: NonZeroUsize,
        seed: impl ErasedDataNode + 'static,
        seed_arguments: Vec<OutputPin<TypedAtConstruction>>,
    ) -> Self {
        Self {
            id,
            history_depth,
            seed: Callee::body(
                "a state's seed",
                Box::new(seed),
                BodySignature::plugged(
                    seed_arguments.iter().map(OutputPin::data_type).collect(),
                    vec![T::data_type()],
                ),
            ),
            seed_arguments,
            seeded_together_with: Vec::new(),
            data_type: PhantomData,
        }
    }

    /// The same state, seeded together with `states`, each by a seed of its
    /// own: an edit of any of their seeds seeds them all again, so they never
    /// mix two seedings. Its own id among them is left out.
    pub fn seeded_together_with(self, states: &[StateId]) -> Self {
        let id = self.id;
        Self {
            seeded_together_with: (states.iter().copied())
                .filter(|state| *state != id)
                .collect(),
            ..self
        }
    }

    /// One pin per seed argument, wired to it: what the reads and the write
    /// of the state carry, so codegen lowers each to what feeds it.
    pub(crate) fn seed_argument_pins(&self) -> Vec<InputPin<TypedAtConstruction>> {
        self.seed_arguments
            .iter()
            .enumerate()
            .map(|(index, argument)| {
                // Only its key is read.
                InputPin::new_connected(
                    format!("seed_argument_{index}"),
                    argument.clone(),
                    slots::Accepts::any(),
                )
            })
            .collect()
    }

    /// The spec with `T` erased to a runtime `DataType`, as the erased DataNodes
    /// hold it.
    pub fn erase(self) -> StateSpecDyn {
        StateSpecDyn {
            id: self.id,
            data_type: T::data_type(),
            history_depth: self.history_depth,
            seed: self.seed,
            seeded_together_with: self.seeded_together_with,
        }
    }
}

impl<T: WithDataType + StaticPinKind + 'static> StateSpec<T> {
    /// Adds to `graph` a read of the state, `steps_ago` a constant.
    pub fn read(&self, graph: &mut DataGraph, steps_ago: i64) -> OutputPin<T> {
        let mut read = DtnStateRead::new(self);
        read.steps_ago
            .connect(graph.add_node(DtnConstant::new(IntegerValue(steps_ago))));
        graph.add_node(read)
    }

    /// Adds to `graph` the write of `next` into the state.
    pub fn write(&self, graph: &mut DataGraph, next: OutputPin<T>) {
        let mut write = DtnStateWrite::new(self);
        write.next.connect(next);
        graph.add_node(write);
    }
}

/// A `StateSpec` with `T` erased to a runtime `DataType`: what the erased
/// `DtnStateReadDyn` / `DtnStateWriteDyn` hold. Its seed arguments are their
/// pins.
#[derive(Debug, Clone)]
pub struct StateSpecDyn {
    pub id: StateId,
    pub data_type: DataType,
    pub history_depth: NonZeroUsize,
    pub seed: Callee,
    pub seeded_together_with: Vec<StateId>,
}
