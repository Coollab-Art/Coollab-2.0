use crate::Callee;
use crate::compile::BodySignature;
use crate::hir_graph::{ErasedHirNode, HirGraph};
use crate::ir::{HirConstant, HirStateRead, HirStateReadDyn, HirStateWrite, HirStateWriteDyn};
use crate::pin::{InputPin, OutputPin, StaticPinKind, TypedAtConstruction};
use crate::roles::forwarded_role_inputs;
use derivative::Derivative;
use runtime::operations::prelude::*;
use slots::prelude::{IntegerValue, Value};
use slots::{AcceptedEncodings, EditingSpec, Form, LeafType, SlotType, Stored};
use std::marker::PhantomData;
use std::num::NonZeroUsize;

/// A state holding a `T`, as the HirNodes reaching it declare it: what codegen
/// collects into the function's `StateDeclaration`. Build one and hand it to
/// the state's `HirStateRead`s and its `HirStateWrite`, so they cannot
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
    /// every HirNode built from this spec, so codegen compiles it once.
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
        seed: impl ErasedHirNode + 'static,
    ) -> Self {
        Self::with_seed_arguments(id, history_depth, seed, Vec::new())
    }

    /// A state seeded by `seed`, called with `seed_arguments` - its parameters,
    /// in order - and seeded again whenever their key changes: the seed runs
    /// only then.
    pub fn with_seed_arguments(
        id: StateId,
        history_depth: NonZeroUsize,
        seed: impl ErasedHirNode + 'static,
        seed_arguments: Vec<OutputPin<TypedAtConstruction>>,
    ) -> Self {
        Self {
            id,
            history_depth,
            seed: Callee::body(
                "a state's seed",
                Box::new(seed),
                BodySignature::plugged(
                    seed_arguments.iter().map(OutputPin::pin_type).collect(),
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

    pub(crate) fn seed_argument_pins(&self) -> Vec<InputPin<TypedAtConstruction>> {
        seed_argument_pins(&self.seed_arguments)
    }

    /// The spec with `T` erased to a runtime `DataType`, as the erased HirNodes
    /// hold it.
    pub fn erase(self) -> StateSpecDyn {
        StateSpecDyn {
            id: self.id,
            data_type: T::data_type(),
            history_depth: self.history_depth,
            seed: self.seed,
            seeded_together_with: self.seeded_together_with,
            stored_as: None,
        }
    }
}

impl<T: WithDataType + StaticPinKind + 'static> StateSpec<T> {
    /// Adds to `graph` a read of the state, `steps_ago` a constant.
    pub fn read(&self, graph: &mut HirGraph, steps_ago: i64) -> OutputPin<T> {
        let mut read = HirStateRead::new(self);
        read.steps_ago
            .connect(graph.add_node(HirConstant::new(IntegerValue(steps_ago))));
        graph.add_node(read)
    }

    /// Adds to `graph` the write of `next` into the state.
    pub fn write(&self, graph: &mut HirGraph, next: OutputPin<T>) {
        let mut write = HirStateWrite::new(self);
        write.next.connect(next);
        graph.add_node(write);
    }
}

/// A `StateSpec` with `T` erased to a runtime `DataType`: what the erased
/// `HirStateReadDyn` / `HirStateWriteDyn` hold. Its seed arguments are their
/// pins.
#[derive(Debug, Clone)]
pub struct StateSpecDyn {
    pub id: StateId,
    pub data_type: DataType,
    pub history_depth: NonZeroUsize,
    pub seed: Callee,
    pub seeded_together_with: Vec<StateId>,
    /// How every part of it with an encoding choice is stored, where its
    /// builder knows it: what its write converts into, and its reads produce.
    /// `None` holds what arrives, known at runtime only.
    pub stored_as: Option<Stored>,
}

/// A state of a data type known once it is built, of one encoding: a
/// particle attribute's buffer. What [`StateSpec`] is for a static type,
/// read and written by the erased HirNodes.
#[derive(Debug, Clone)]
pub struct StateSpecOfEncoding {
    spec: StateSpecDyn,
    seed_arguments: Vec<OutputPin<TypedAtConstruction>>,
}

impl StateSpecOfEncoding {
    /// A state of data stored as `stored_as`, in `form`, seeded as
    /// [`StateSpec::with_seed_arguments`] is.
    pub fn with_seed_arguments(
        id: StateId,
        history_depth: NonZeroUsize,
        stored_as: Stored,
        form: Form,
        seed: impl ErasedHirNode + 'static,
        seed_arguments: Vec<OutputPin<TypedAtConstruction>>,
    ) -> Self {
        let data_type = DataType::Slot(SlotType::Leaf(LeafType::holding(
            &stored_as.encoding(),
            form,
        )));
        Self {
            spec: StateSpecDyn {
                id,
                data_type: data_type.clone(),
                history_depth,
                seed: Callee::body(
                    "a state's seed",
                    Box::new(seed),
                    BodySignature::plugged(
                        seed_arguments.iter().map(OutputPin::pin_type).collect(),
                        vec![data_type],
                    ),
                ),
                seeded_together_with: Vec::new(),
                stored_as: Some(stored_as),
            },
            seed_arguments,
        }
    }

    /// [`StateSpec::seeded_together_with`].
    pub fn seeded_together_with(mut self, states: &[StateId]) -> Self {
        let id = self.spec.id;
        self.spec.seeded_together_with = (states.iter().copied())
            .filter(|state| *state != id)
            .collect();
        self
    }

    #[cfg(test)]
    pub fn id(&self) -> StateId {
        self.spec.id
    }

    /// Adds to `graph` a read of the state, `steps_ago` a constant.
    pub fn read(&self, graph: &mut HirGraph, steps_ago: i64) -> OutputPin<TypedAtConstruction> {
        let mut steps_ago_pin = steps_ago_pin(self.spec.history_depth);
        steps_ago_pin.connect(graph.add_node(HirConstant::new(IntegerValue(steps_ago))));
        graph.add_node(HirStateReadDyn {
            state: self.spec.clone(),
            steps_ago: steps_ago_pin,
            seed_arguments: seed_argument_pins(&self.seed_arguments),
            role_inputs: forwarded_role_inputs([&self.spec.seed]),
        })
    }

    /// Adds to `graph` the write of `next` into the state, converted into
    /// its encoding.
    pub fn write(&self, graph: &mut HirGraph, next: OutputPin<TypedAtConstruction>) {
        let accepts = self
            .spec
            .stored_as
            .map_or(AcceptedEncodings::Any, |stored| {
                AcceptedEncodings::only(stored.encoding())
            });
        graph.add_node(HirStateWriteDyn {
            state: self.spec.clone(),
            next: InputPin::new_connected("next", next, accepts),
            seed_arguments: seed_argument_pins(&self.seed_arguments),
        });
    }
}

/// One pin per seed argument, wired to it: what the reads and the write of
/// a state carry, so codegen lowers each to what feeds it.
fn seed_argument_pins(
    seed_arguments: &[OutputPin<TypedAtConstruction>],
) -> Vec<InputPin<TypedAtConstruction>> {
    (seed_arguments.iter().enumerate())
        .map(|(index, argument)| {
            // Only its key is read.
            InputPin::new_connected(
                format!("seed_argument_{index}"),
                argument.clone(),
                AcceptedEncodings::Any,
            )
        })
        .collect()
}

/// A read's `steps_ago`, 1 unless wired. Below 0 nothing is in the past, and
/// past `history_depth` nothing is kept; 0 is refused in what feeds what a
/// step changes, which only the runtime knows. The runtime guards all three -
/// a stored value can drive the pin past whatever the editor allows - and
/// treats a bad value as a miss.
pub(super) fn steps_ago_pin(history_depth: NonZeroUsize) -> InputPin<DtyInteger> {
    InputPin::new("steps_ago")
        .with_default(Value::Integer(IntegerValue(1)))
        .with_editing_spec(EditingSpec::of_soft_range(0.0, history_depth.get() as f64))
}
