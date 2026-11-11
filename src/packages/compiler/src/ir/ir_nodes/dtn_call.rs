use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::{Callee, Signature};
use runtime::operations::AuthoredId;
use runtime::operations::prelude::DataType;

/// A call of a unit compiled on its own - a scene placed in a graph - with
/// one input pin per parameter of its entry function, wired like any
/// node's. Its callee compiles when the graph holding the call does, in a
/// task of its own; codegen then links the callee's module into the one
/// being built: its functions are added once whatever calls them, and each
/// call keeps its own state. See `224-Scenes as Called Functions.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnCall {
    pub label: String,
    /// The node that placed it, if one did: what its callee's state is kept
    /// under, across a recompile, and what its callee's errors and warnings
    /// point at.
    pub placed_by: Option<AuthoredId>,
    callee: Callee,
    arguments: Vec<InputPin<TypedAtConstruction>>,
    output: OutputPinSpec,
}

impl DtnCall {
    /// A call of `callee`, whose entry function takes and returns what
    /// `signature` says.
    pub fn new(label: impl Into<String>, signature: &Signature, callee: Callee) -> Self {
        Self {
            label: label.into(),
            placed_by: None,
            callee,
            arguments: signature.inputs.clone(),
            output: signature.output.clone(),
        }
    }

    pub fn callee(&self) -> &Callee {
        &self.callee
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
        self.output.data_type.clone()
    }
}

impl TypedDataNode for DtnCall {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnCall {
    fn into_node(self) -> IrNode {
        IrNode::Call(Box::new(self))
    }
}
