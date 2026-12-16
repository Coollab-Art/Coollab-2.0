use super::state_spec::steps_ago_pin;
use super::{StateSpec, StateSpecDyn};
use crate::Callee;
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{ForwardsRoles, IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use crate::roles::forwarded_role_inputs;
use derivative::Derivative;
use runtime::operations::prelude::*;
use slots::ProducedEncoding;

/// Outputs the value `state` had `steps_ago` steps back, or on a miss its
/// seed (`StateDeclaration::seed`). In what feeds what a step changes - a
/// state's write, a switcher, a scene with a state of its own - `steps_ago`
/// is 1 or more: the value this step writes is not there yet; in what only
/// shows the state, 0 is what this step wrote. See `227-State Node.md`.
#[derive(Derivative, HirNode)]
#[derivative(Debug(bound = ""), Clone(bound = ""))]
#[hir_node(no_default)]
pub struct HirStateRead<T: WithDataType> {
    #[hir_node(callees)]
    pub state: StateSpec<T>,
    pub steps_ago: InputPin<DtyInteger>,
    /// Wired to the state's seed arguments (`StateSpec::with_seed_arguments`).
    seed_arguments: Vec<InputPin<TypedAtConstruction>>,
    /// The roles its state's seed reads, which it forwards.
    role_inputs: Vec<InputPin<TypedAtConstruction>>,
}

impl<T: WithDataType> HirStateRead<T> {
    pub fn new(state: &StateSpec<T>) -> Self {
        let mut node = hir_state_read_with_pins!({
            state: state.clone(),
            seed_arguments: state.seed_argument_pins(),
            role_inputs: forwarded_role_inputs([&state.seed]),
        });
        node.steps_ago = steps_ago_pin(state.history_depth);
        node
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        // What was written into it, its seed or a step's.
        vec![
            OutputPinSpec::new("output", T::data_type())
                .with_part_produces(|_| ProducedEncoding::AtRuntime),
        ]
    }
}

impl<T: WithDataType + StaticPinKind> IntoIrNode for HirStateRead<T> {
    fn into_node(self) -> IrNode {
        IrNode::StateRead(HirStateReadDyn {
            state: self.state.erase(),
            steps_ago: self.steps_ago,
            seed_arguments: self.seed_arguments,
            role_inputs: self.role_inputs,
        })
    }
}

impl<T: WithDataType + StaticPinKind> TypedHirNode for HirStateRead<T> {
    type Outputs = OutputPin<T>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

/// The erased `StateRead` payload stored in the graph, with `T` erased to a
/// runtime `DataType`. Built via the typed `HirStateRead<T>`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirStateReadDyn {
    #[hir_node(callees)]
    pub state: StateSpecDyn,
    pub steps_ago: InputPin<DtyInteger>,
    pub seed_arguments: Vec<InputPin<TypedAtConstruction>>,
    pub(super) role_inputs: Vec<InputPin<TypedAtConstruction>>,
}

impl HirStateReadDyn {
    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        // What was written into it, its seed or a step's: in the encoding
        // its write converts into, where its builder knows it.
        let produces = self
            .state
            .stored_as
            .map_or(ProducedEncoding::AtRuntime, ProducedEncoding::stored);
        vec![
            OutputPinSpec::new("output", self.state.data_type.clone())
                .with_part_produces(|_| produces.clone()),
        ]
    }
}

impl ForwardsRoles for HirStateReadDyn {
    fn role_inputs(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.role_inputs
    }

    fn role_inputs_mut(&mut self) -> &mut Vec<InputPin<TypedAtConstruction>> {
        &mut self.role_inputs
    }

    fn bodies(&self) -> Vec<&Callee> {
        vec![&self.state.seed]
    }
}

impl DataOutputNode for HirStateReadDyn {
    fn data_type(&self) -> DataType {
        self.state.data_type.clone()
    }
}

impl TypedHirNode for HirStateReadDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirStateReadDyn {
    fn into_node(self) -> IrNode {
        IrNode::StateRead(self)
    }
}
