use super::StateSpec;
use crate::data_graph::{DataNode, ErasedDataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use std::fmt::Debug;
use runtime::operations::prelude::*;

/// An output-less sink: writes `next` as `state`'s value in this step, run
/// by force-resolution regardless of references, and in a step only. A
/// function writes a state once at most; consumers wanting this step's value
/// read its producer directly. See `227-State Node.md` and `104-Zero-Output
/// IrNodes.md`.
#[derive(Derivative, DataNode)]
#[derivative(Debug, Clone)]
#[data_node(no_default)]
pub struct DtnStateWrite<T: WithDataType + StaticPinKind + Debug> {
    pub state: StateSpec<T>,
    pub next: InputPin<T>,
}

impl<T: WithDataType + StaticPinKind + Debug> DtnStateWrite<T> {
    pub fn new(state: &StateSpec<T>) -> Self {
        dtn_state_write_with_pins!({
            state: state.clone(),
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![]
    }
}

impl<T: WithDataType + StaticPinKind + Debug> IntoIrNode for DtnStateWrite<T> {
    fn into_node(self) -> IrNode {
        let mut next = InputPin::new_typed(self.next.name, T::DATA_TYPE);
        next.from = self.next.from;
        IrNode::StateWrite(DtnStateWriteDyn {
            id: self.state.id,
            data_type: T::DATA_TYPE,
            history_depth: self.state.history_depth,
            initial: self.state.initial,
            next,
        })
    }
}

/// A sink: it writes the state and produces nothing.
impl<T: WithDataType + StaticPinKind + Debug> TypedDataNode for DtnStateWrite<T> {
    type Outputs = ();
    fn expand_into(self, graph: &mut IrGraph) {
        graph.add_erased_node(self.into_node());
    }
}

/// The erased `StateWrite` payload stored in the graph, the state's data
/// type a value. Built via the typed `DtnStateWrite<T>`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnStateWriteDyn {
    pub id: StateId,
    pub data_type: DataType,
    pub history_depth: usize,
    pub initial: Box<dyn ErasedDataNode>,
    pub next: InputPin<TypedAtConstruction>,
}

impl DtnStateWriteDyn {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![]
    }
}
