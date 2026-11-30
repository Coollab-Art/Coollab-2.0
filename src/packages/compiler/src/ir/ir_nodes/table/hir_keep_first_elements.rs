use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, PinType, TypedAtConstruction, same_as_pin};
use runtime::operations::prelude::*;
use slots::MemberPath;
use utils::{Result, internal_error};

/// The first `count` elements of `buffer`, a buffer of any ValueType - a Table's
/// column - all of them when it has fewer (`OpKeepFirstElements`): a buffer
/// of the same type, in the encoding it received.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirKeepFirstElements {
    pub label: Option<String>,
    pub buffer: InputPin<TypedAtConstruction>,
    pub count: InputPin<DtyInteger>,
}

impl HirKeepFirstElements {
    /// Of a buffer of `buffer_type`. Errs on another type.
    pub fn new(buffer_type: DataType) -> Result<Self> {
        if buffer_type
            .as_slot()
            .and_then(|slot_type| slot_type.column_type())
            .is_none()
        {
            return Err(internal_error!(
                "the first elements of a {buffer_type}, not a buffer"
            ));
        }
        Ok(Self {
            label: None,
            // Kept as it is.
            buffer: InputPin::new_typed("buffer", buffer_type)
                .with_part_accepts(slots::Accepts::Any),
            count: InputPin::new("count"),
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![
            OutputPinSpec::new("output", self.pin_type())
                .with_produces(vec![(MemberPath::root(), same_as_pin(&self.buffer.name))]),
        ]
    }
}

impl DynOutputNode for HirKeepFirstElements {
    fn pin_type(&self) -> PinType {
        self.buffer.pin_type()
    }
}

impl IntoIrNode for HirKeepFirstElements {
    fn into_node(self) -> IrNode {
        IrNode::KeepFirstElements(self)
    }
}

impl TypedHirNode for HirKeepFirstElements {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
