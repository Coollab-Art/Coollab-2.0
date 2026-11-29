use super::{StateSpec, StateSpecDyn};
use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use slots::Accepts;

/// An output-less sink: writes `next` as `state`'s value in this step. Runs
/// even though nothing reads its output, and only when the simulation steps,
/// never when it renders. A function writes a state once at most, in the function its reads are in;
/// consumers wanting this step's value read its producer directly, or read
/// the state 0 steps ago where they feed nothing a step changes. See
/// `227-State Node.md` and `104-Zero-Output IrNodes.md`.
#[derive(Derivative, DataNode)]
#[derivative(Debug(bound = ""), Clone(bound = ""))]
#[data_node(no_default)]
pub struct DtnStateWrite<T: WithDataType + StaticPinKind> {
    pub state: StateSpec<T>,
    /// Held as it arrives, whatever its encoding.
    #[data_node(accepts_parts = Accepts::Any)]
    pub next: InputPin<T>,
    /// Wired to the state's seed arguments, whose key stamps what it writes
    /// (`StateSpec::with_seed_arguments`).
    seed_arguments: Vec<InputPin<TypedAtConstruction>>,
}

impl<T: WithDataType + StaticPinKind> DtnStateWrite<T> {
    pub fn new(state: &StateSpec<T>) -> Self {
        dtn_state_write_with_pins!({
            state: state.clone(),
            seed_arguments: state.seed_argument_pins(),
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![]
    }
}

impl<T: WithDataType + StaticPinKind> IntoIrNode for DtnStateWrite<T> {
    fn into_node(self) -> IrNode {
        IrNode::StateWrite(DtnStateWriteDyn {
            state: self.state.erase(),
            next: self.next.erase(),
            seed_arguments: self.seed_arguments,
        })
    }
}

impl<T: WithDataType + StaticPinKind> TypedDataNode for DtnStateWrite<T> {
    type Outputs = ();
    fn expand_into(self, graph: &mut IrGraph) {
        graph.add_atomic(self)
    }
}

/// The erased `StateWrite` payload stored in the graph, with `T` erased to a
/// runtime `DataType`. Built via the typed `DtnStateWrite<T>`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnStateWriteDyn {
    pub state: StateSpecDyn,
    pub next: InputPin<TypedAtConstruction>,
    pub seed_arguments: Vec<InputPin<TypedAtConstruction>>,
}

impl DtnStateWriteDyn {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![]
    }
}

impl TypedDataNode for DtnStateWriteDyn {
    type Outputs = ();
    fn expand_into(self, graph: &mut IrGraph) {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnStateWriteDyn {
    fn into_node(self) -> IrNode {
        IrNode::StateWrite(self)
    }
}
