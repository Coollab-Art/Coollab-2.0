use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode, packed_rows_type};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Accepts, Encoding};

/// The rows of a Table's columns packed into one buffer of floats (`OpPackRows`): `columns[i]`
/// written in `encodings[i]`, sorted by `columns[sorted_by]` when it is set. What `HirPackRows`
/// expands into.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirPackColumns {
    pub label: Option<String>,
    pub(crate) columns: Vec<InputPin<TypedAtConstruction>>,
    pub(crate) encodings: Vec<Encoding>,
    pub(crate) sorted_by: Option<usize>,
}

impl HirPackColumns {
    /// One pin per column, `column_<index>` of `column_types[index]`, each taken as it arrives.
    pub fn new(
        column_types: Vec<DataType>,
        encodings: Vec<Encoding>,
        sorted_by: Option<usize>,
    ) -> Self {
        let columns = (column_types.into_iter().enumerate())
            .map(|(index, data_type)| {
                InputPin::new_typed(&format!("column_{index}"), data_type)
                    .with_part_accepts(Accepts::Any)
            })
            .collect();
        Self {
            label: None,
            columns,
            encodings,
            sorted_by,
        }
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("rows", self.data_type())]
    }
}

impl DataOutputNode for HirPackColumns {
    fn data_type(&self) -> DataType {
        packed_rows_type()
    }
}

impl IntoIrNode for HirPackColumns {
    fn into_node(self) -> IrNode {
        IrNode::PackColumns(self)
    }
}

impl TypedHirNode for HirPackColumns {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
