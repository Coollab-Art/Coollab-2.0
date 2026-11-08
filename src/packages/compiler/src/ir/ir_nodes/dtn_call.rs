use crate::Signature;
use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinAddress, OutputPinSpec, TypedAtConstruction};
use runtime::operations::Module;
use runtime::operations::prelude::DataType;
use std::sync::Arc;

/// A call of a module compiled on its own - a scene placed in a graph - with
/// one input pin per parameter of the module's entry function, wired like
/// any node's. Codegen links the module into the one being built: its
/// functions are added once whatever calls them, and each call keeps its own
/// state. See `224-Scenes as Called Functions.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnCall {
    pub label: Option<String>,
    pub module: Arc<Module>,
    arguments: Vec<InputPin<TypedAtConstruction>>,
    output: OutputPinSpec,
}

impl DtnCall {
    /// A call of `module`, whose entry function takes and returns what
    /// `signature` says.
    pub fn new(label: impl Into<String>, signature: &Signature, module: Arc<Module>) -> Self {
        Self {
            label: Some(label.into()),
            module,
            arguments: signature.inputs.clone(),
            output: signature.output.clone(),
        }
    }

    pub fn arguments(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.arguments
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![self.output.clone()]
    }
}

impl DynOutputNode for DtnCall {
    fn data_type(&self) -> DataType {
        self.output.data_type
    }
}

impl TypedDataNode for DtnCall {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let data_type = self.output.data_type;
        let index = graph.add_erased_node(IrNode::Call(Box::new(self)));
        OutputPin::new_typed(OutputPinAddress::new(index), data_type)
    }
}
