use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::Role;

/// The erased parameter stored in the graph: what the caller passes at
/// `index`, its position among the function's parameters. `data_type` is
/// what the parent wires (Image for a subgraph image input, a value for a
/// `DtnMatchOption` case); `role`, the part it plays, by which the driver
/// fills the entry function's. A Bundle is one parameter, which codegen
/// flattens into one per simple part (`SlotType::leaves`), as a call passes
/// its arguments.
#[derive(Debug, Clone, DataNode)]
pub struct DtnParameterDyn {
    pub index: usize,
    pub data_type: DataType,
    pub role: Option<Role>,
    /// The input of a graph it reads, which names it to a driver: the root's
    /// own inputs are given by name (`EntryParameter::Input`).
    pub name: Option<String>,
}

impl DtnParameterDyn {
    pub fn new(index: usize, data_type: DataType) -> Self {
        Self {
            index,
            data_type,
            role: None,
            name: None,
        }
    }

    pub fn with_role(self, role: Role) -> Self {
        Self {
            role: Some(role),
            ..self
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        // Its caller's argument.
        vec![
            OutputPinSpec::new("output", self.data_type.clone())
                .with_part_produces(|_| slots::Produces::AtRuntime),
        ]
    }
}

/// Goes into either graph with a plain `add_node`, like every other DataNode.
impl TypedDataNode for DtnParameterDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnParameterDyn {
    fn into_node(self) -> IrNode {
        IrNode::Parameter(self)
    }
}

impl DynOutputNode for DtnParameterDyn {
    fn data_type(&self) -> DataType {
        self.data_type.clone()
    }
}
