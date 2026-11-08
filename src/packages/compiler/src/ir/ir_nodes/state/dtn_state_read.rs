use super::StateSpec;
use crate::data_graph::{DataNode, ErasedDataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinAddress, OutputPinSpec, StaticPinKind};
use derivative::Derivative;
use runtime::operations::prelude::*;
use values::prelude::{IntMetadata, ValueMetadata};

/// Outputs the value `state` had `frames_ago` steps back (`>= 1`: the value
/// this step writes is not there yet when the read runs). On a miss - nothing
/// written that far back yet, or further back than its history reaches - it
/// runs the state's initial generator. See `227-State Node.md`.
#[derive(Derivative, DataNode)]
#[derivative(Debug(bound = ""), Clone(bound = ""))]
#[data_node(no_default)]
pub struct DtnStateRead<T: WithDataType> {
    pub state: StateSpec<T>,
    pub frames_ago: InputPin<DtyInt>,
}

impl<T: WithDataType> DtnStateRead<T> {
    pub fn new(state: &StateSpec<T>) -> Self {
        let mut node = dtn_state_read_with_pins!({
            state: state.clone(),
        });
        // 0 would be the value this step writes, which is not there yet. The
        // runtime still guards this - a variable can drive the pin past
        // whatever the editor allows - and treats a bad value as a miss.
        node.frames_ago = node
            .frames_ago
            .with_metadata(ValueMetadata::Int(IntMetadata {
                default: 1,
                min: Some(1),
                max: None,
                steps: None,
            }));
        node
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", T::DATA_TYPE)]
    }
}

impl<T: WithDataType + StaticPinKind> IntoIrNode for DtnStateRead<T> {
    fn into_node(self) -> IrNode {
        IrNode::StateRead(DtnStateReadDyn {
            id: self.state.id,
            data_type: T::DATA_TYPE,
            history_depth: self.state.history_depth,
            initial: self.state.initial,
            frames_ago: self.frames_ago,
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

/// The erased `StateRead` payload stored in the graph, the state's data type
/// a value. Built via the typed `DtnStateRead<T>`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnStateReadDyn {
    pub id: StateId,
    pub data_type: DataType,
    pub history_depth: usize,
    pub initial: Box<dyn ErasedDataNode>,
    pub frames_ago: InputPin<DtyInt>,
}

impl DtnStateReadDyn {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type)]
    }
}
