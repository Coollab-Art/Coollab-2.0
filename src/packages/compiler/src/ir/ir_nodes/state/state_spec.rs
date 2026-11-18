use crate::Callee;
use crate::callee::ForwardsRoles;
use crate::data_graph::ErasedDataNode;
use derivative::Derivative;
use runtime::operations::prelude::*;
use std::marker::PhantomData;
use std::num::NonZeroUsize;

/// A state holding a `T`, as the nodes reaching it declare it: what codegen
/// collects into the function's `StateDeclaration`. Build one and hand it to
/// the state's `DtnStateRead`s and its `DtnStateWrite`, so they cannot
/// disagree. See `227-State Node.md`.
#[derive(Derivative)]
#[derivative(Debug(bound = ""), Clone(bound = ""))]
pub struct StateSpec<T: WithDataType> {
    pub id: StateId,
    /// How many steps back a read may look; too small, and a read silently
    /// shows the initial value.
    pub history_depth: NonZeroUsize,
    /// The generator giving the state's value before anything was written -
    /// a unit of its own, compiled on its own. Signature: no parameters, one
    /// `T` out. Shared by every node built from this spec, so codegen
    /// compiles it once.
    pub initial: Callee,
    data_type: PhantomData<T>,
}

impl<T: WithDataType> StateSpec<T> {
    pub fn new(
        id: StateId,
        history_depth: NonZeroUsize,
        initial: impl ErasedDataNode + 'static,
    ) -> Self {
        Self {
            id,
            history_depth,
            initial: Callee::body(
                "a state's initial value",
                Box::new(initial),
                Vec::new(),
                vec![T::data_type()],
                ForwardsRoles::Yes,
            ),
            data_type: PhantomData,
        }
    }

    /// The spec with `T` erased to a runtime `DataType`, as the erased nodes
    /// hold it.
    pub fn erase(self) -> StateSpecDyn {
        StateSpecDyn {
            id: self.id,
            data_type: T::data_type(),
            history_depth: self.history_depth,
            initial: self.initial,
        }
    }
}

/// A `StateSpec` with `T` erased to a runtime `DataType`: what the erased
/// `DtnStateReadDyn` / `DtnStateWriteDyn` hold.
#[derive(Debug, Clone)]
pub struct StateSpecDyn {
    pub id: StateId,
    pub data_type: DataType,
    pub history_depth: NonZeroUsize,
    pub initial: Callee,
}
