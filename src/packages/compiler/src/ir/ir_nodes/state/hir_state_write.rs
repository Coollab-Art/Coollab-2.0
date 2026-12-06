use super::{StateSpec, StateSpecDyn};
use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use slots::AcceptedEncodings;

/// An output-less sink: writes `next` as `state`'s value in this step. Runs
/// even though nothing reads its output, and only when the simulation steps,
/// never when it renders. A function writes a state once at most, in the function its reads are in;
/// consumers wanting this step's value read its producer directly, or read
/// the state 0 steps ago where they feed nothing a step changes. See
/// `227-State Node.md` and `104-Zero-Output IrNodes.md`.
#[derive(Derivative, HirNode)]
#[derivative(Debug(bound = ""), Clone(bound = ""))]
#[hir_node(no_default)]
pub struct HirStateWrite<T: WithDataType + StaticPinKind> {
    #[hir_node(callees)]
    pub state: StateSpec<T>,
    /// Held as it arrives, whatever its encoding.
    #[hir_node(part_encodings = AcceptedEncodings::Any)]
    pub next: InputPin<T>,
    /// Wired to the state's seed arguments, whose key stamps what it writes
    /// (`StateSpec::with_seed_arguments`).
    seed_arguments: Vec<InputPin<TypedAtConstruction>>,
}

impl<T: WithDataType + StaticPinKind> HirStateWrite<T> {
    pub fn new(state: &StateSpec<T>) -> Self {
        hir_state_write_with_pins!({
            state: state.clone(),
            seed_arguments: state.seed_argument_pins(),
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![]
    }
}

impl<T: WithDataType + StaticPinKind> IntoIrNode for HirStateWrite<T> {
    fn into_node(self) -> IrNode {
        IrNode::StateWrite(HirStateWriteDyn {
            state: self.state.erase(),
            next: self.next.erase(),
            seed_arguments: self.seed_arguments,
        })
    }
}

impl<T: WithDataType + StaticPinKind> TypedHirNode for HirStateWrite<T> {
    type Outputs = ();
    fn expand_into(self, graph: &mut IrGraph) {
        graph.add_atomic(self)
    }
}

/// The erased `StateWrite` payload stored in the graph, with `T` erased to a
/// runtime `DataType`. Built via the typed `HirStateWrite<T>`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirStateWriteDyn {
    #[hir_node(callees)]
    pub state: StateSpecDyn,
    pub next: InputPin<TypedAtConstruction>,
    pub seed_arguments: Vec<InputPin<TypedAtConstruction>>,
}

impl HirStateWriteDyn {
    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![]
    }
}

impl TypedHirNode for HirStateWriteDyn {
    type Outputs = ();
    fn expand_into(self, graph: &mut IrGraph) {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirStateWriteDyn {
    fn into_node(self) -> IrNode {
        IrNode::StateWrite(self)
    }
}
