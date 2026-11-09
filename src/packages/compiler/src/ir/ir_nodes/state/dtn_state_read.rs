use super::{StateSpec, StateSpecDyn};
use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinAddress, OutputPinSpec, StaticPinKind};
use derivative::Derivative;
use runtime::operations::prelude::*;
use values::prelude::{IntMetadata, ValueMetadata};

/// Outputs the value `state` had `steps_ago` steps back (`>= 1`: the value
/// this step writes is not there yet when the read runs), or on a miss its
/// initial value (`StateDeclaration::initial`). See `227-State Node.md`.
#[derive(Derivative, DataNode)]
#[derivative(Debug(bound = ""), Clone(bound = ""))]
#[data_node(no_default)]
pub struct DtnStateRead<T: WithDataType> {
    pub state: StateSpec<T>,
    pub steps_ago: InputPin<DtyInt>,
}

impl<T: WithDataType> DtnStateRead<T> {
    pub fn new(state: &StateSpec<T>) -> Self {
        let mut node = dtn_state_read_with_pins!({
            state: state.clone(),
        });
        // 0 would be the value this step writes, which is not there yet, and
        // past the depth nothing is kept. The runtime still guards both - a
        // variable can drive the pin past whatever the editor allows - and
        // treats a bad value as a miss.
        node.steps_ago = node
            .steps_ago
            .with_metadata(ValueMetadata::Int(IntMetadata {
                default: 1,
                min: Some(1),
                max: Some(i64::try_from(state.history_depth.get()).unwrap_or(i64::MAX)),
                steps: None,
            }));
        node
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", T::data_type())]
    }
}

impl<T: WithDataType + StaticPinKind> IntoIrNode for DtnStateRead<T> {
    fn into_node(self) -> IrNode {
        IrNode::StateRead(DtnStateReadDyn {
            state: self.state.erase(),
            steps_ago: self.steps_ago,
        })
    }
}

impl<T: WithDataType + StaticPinKind> TypedDataNode for DtnStateRead<T> {
    type Outputs = OutputPin<T>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let index = graph.add_erased_node(self.into_node());
        OutputPin::new(OutputPinAddress::new(index))
    }
}

/// The erased `StateRead` payload stored in the graph, with `T` erased to a
/// runtime `DataType`. Built via the typed `DtnStateRead<T>`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnStateReadDyn {
    pub state: StateSpecDyn,
    pub steps_ago: InputPin<DtyInt>,
}

impl DtnStateReadDyn {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.state.data_type.clone())]
    }
}
