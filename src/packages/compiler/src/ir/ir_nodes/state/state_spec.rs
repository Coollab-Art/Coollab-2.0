use crate::data_graph::ErasedDataNode;
use derivative::Derivative;
use runtime::operations::prelude::*;
use std::marker::PhantomData;

/// A state holding a `T`, as the nodes reaching it declare it: what codegen
/// collects into the function's `StateDeclaration`. Build one and hand it to
/// the state's `DtnStateRead`s and its `DtnStateWrite`, so they cannot
/// disagree. See `227-State Node.md`.
#[derive(Derivative)]
#[derivative(Debug(bound = ""), Clone(bound = ""))]
pub struct StateSpec<T: WithDataType> {
    pub id: StateId,
    /// How many steps back a read may look. Required: too small a depth is
    /// a read silently showing the initial value.
    pub history_depth: usize,
    /// The generator giving the state's value before anything was written -
    /// a separate compilation unit, held **unexpanded** so `codegen` puts it
    /// through the whole chain (see `compile`). Signature: no parameters, one
    /// `T` out.
    pub initial: Box<dyn ErasedDataNode>,
    data_type: PhantomData<T>,
}

impl<T: WithDataType> StateSpec<T> {
    pub fn new(id: StateId, history_depth: usize, initial: impl ErasedDataNode + 'static) -> Self {
        Self {
            id,
            history_depth,
            initial: Box::new(initial),
            data_type: PhantomData,
        }
    }
}
