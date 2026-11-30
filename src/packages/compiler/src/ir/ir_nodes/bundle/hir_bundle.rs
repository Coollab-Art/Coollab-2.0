use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::{Bundle, SlotType};

/// Gathers its members, one pin each, named and typed after it, into one
/// Bundle: one wire for what a graph outputs or passes to a call.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirBundle {
    pub label: Option<String>,
    bundle: Bundle,
    optional: bool,
    pub(crate) members: Vec<InputPin<TypedAtConstruction>>,
}

impl HirBundle {
    pub fn new(bundle: Bundle) -> Self {
        Self::with_optional(bundle, false)
    }

    /// Optional when `optional`, each of its member pins then optional.
    pub fn with_optional(bundle: Bundle, optional: bool) -> Self {
        let members = bundle
            .members()
            .iter()
            .map(|member| {
                let slot_type = member.slot_type.clone().optional_if(optional);
                // It gathers its members as they arrive.
                let mut pin = InputPin::new_typed(member.id.as_str(), DataType::Slot(slot_type))
                    .with_part_accepts(slots::Accepts::Any);
                pin.role = member.role.clone();
                pin
            })
            .collect();
        Self {
            label: None,
            bundle,
            optional,
            members,
        }
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.pin_type())]
    }
}

impl DynOutputNode for HirBundle {
    fn pin_type(&self) -> PinType {
        DataType::Slot(SlotType::Bundle {
            bundle: self.bundle.clone(),
            optional: self.optional,
        })
        .into()
    }
}

impl TypedHirNode for HirBundle {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirBundle {
    fn into_node(self) -> IrNode {
        IrNode::Bundle(Box::new(self))
    }
}
