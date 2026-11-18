use crate::Callee;
use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::AuthoredId;
use runtime::operations::prelude::DataType;
use slots::{InputSlot, Interface};
use utils::{Result, internal_error};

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
    /// `interface` declares, one pin per input named after its slot. Errs
    /// unless it declares exactly one output.
    pub fn new(label: impl Into<String>, interface: &Interface, callee: Callee) -> Result<Self> {
        let [output] = interface.outputs.as_slice() else {
            return Err(internal_error!(
                "a call has one output, but the scene declares {}",
                interface.outputs.len()
            ));
        };
        Ok(Self {
            label: label.into(),
            placed_by: None,
            callee,
            arguments: interface.inputs.iter().map(argument_pin).collect(),
            output: OutputPinSpec::new(
                output.contract.id.as_str(),
                DataType::Slot(output.contract.slot_type.clone()),
            ),
        })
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

fn argument_pin(slot: &InputSlot) -> InputPin<TypedAtConstruction> {
    let mut pin = InputPin::new_typed(
        slot.contract.id.as_str(),
        DataType::Slot(slot.contract.slot_type.clone()),
    );
    pin.label = slot.label.clone();
    pin.description = slot.description.clone();
    pin.role = slot.contract.role.clone();
    if let Some(editing) = &slot.editing_spec {
        pin.metadata = Some(editing.clone());
    }
    pin
}
