use crate::Signature;
use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinAddress, OutputPinSpec, TypedAtConstruction};
use runtime::operations::{AuthoredId, Module};
use runtime::operations::prelude::DataType;
use std::sync::Arc;

/// A call of a module compiled on its own - a scene placed in a graph - with
/// one input pin per parameter of the module's entry function, wired like
/// any node's. Codegen links the module into the one being built: its
/// functions are added once whatever calls them, and each call keeps its own
/// state. See `224-Scenes as Called Functions.md`.
#[derive(Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnCall {
    pub label: String,
    /// The node placing it, if one did: what its callee's state is kept
    /// under, across a recompile (`OpCall::site`).
    pub site: Option<AuthoredId>,
    module: Arc<Module>,
    arguments: Vec<InputPin<TypedAtConstruction>>,
    output: OutputPinSpec,
}

impl DtnCall {
    /// A call of `module`, whose entry function takes and returns what
    /// `signature` says, placed by the node `site`.
    pub fn new(
        label: impl Into<String>,
        site: Option<AuthoredId>,
        signature: &Signature,
        module: Arc<Module>,
    ) -> Self {
        Self {
            label: label.into(),
            site,
            module,
            arguments: signature.inputs.clone(),
            output: signature.output.clone(),
        }
    }

    pub fn module(&self) -> &Arc<Module> {
        &self.module
    }

    pub fn arguments(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.arguments
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![self.output.clone()]
    }
}

/// The callee by its entry's id, not its whole code.
impl std::fmt::Debug for DtnCall {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DtnCall")
            .field("label", &self.label)
            .field("site", &self.site)
            .field("entry", &self.module.entry())
            .field("arguments", &self.arguments)
            .field("output", &self.output)
            .finish()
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
