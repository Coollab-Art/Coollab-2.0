use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::{Bundle, SlotType};

/// Gathers its members, one pin each, named and typed after it, into one
/// Bundle: one wire for what a graph outputs or passes to a call.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnBundle {
    pub label: Option<String>,
    bundle: Bundle,
    pub(crate) members: Vec<InputPin<TypedAtConstruction>>,
}

impl DtnBundle {
    pub fn new(bundle: Bundle) -> Self {
        let members = bundle
            .members()
            .iter()
            .map(|member| {
                let mut pin = InputPin::new_typed(
                    member.id.as_str(),
                    DataType::Slot(member.slot_type.clone()),
                );
                pin.role = member.role.clone();
                pin
            })
            .collect();
        Self {
            label: None,
            bundle,
            members,
        }
    }

    pub fn bundle(&self) -> &Bundle {
        &self.bundle
    }

    pub(crate) fn members(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.members
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DynOutputNode for DtnBundle {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::bundle(self.bundle.clone()))
    }
}

impl TypedDataNode for DtnBundle {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnBundle {
    fn into_node(self) -> IrNode {
        IrNode::Bundle(Box::new(self))
    }
}
