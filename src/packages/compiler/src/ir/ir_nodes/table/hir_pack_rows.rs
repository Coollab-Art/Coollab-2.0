use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode, packed_rows_type};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Accepts, Encoding};
use utils::Result;

/// The rows of a Table's columns packed into one buffer of floats (`OpPackRows`): each column
/// [`Self::add_column`] adds written in its encoding, the rows sorted by the column `sorted_by`
/// when it is set. What `HirPackTable` expands into.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirPackRows {
    pub label: Option<String>,
    pub(crate) columns: Vec<InputPin<TypedAtConstruction>>,
    pub(crate) encodings: Vec<Encoding>,
    pub(crate) sorted_by: Option<usize>,
}

impl HirPackRows {
    /// No column yet, the rows sorted by the `sorted_by`-th added when it is set.
    pub fn new(sorted_by: Option<usize>) -> Self {
        Self {
            label: None,
            columns: Vec::new(),
            encodings: Vec::new(),
            sorted_by,
        }
    }

    /// Packs `column`, of `data_type`, in `encoding` after the columns added before it.
    pub fn add_column(
        &mut self,
        column: OutputPin<TypedAtConstruction>,
        data_type: DataType,
        encoding: Encoding,
    ) -> Result<()> {
        let mut pin = InputPin::new_typed(format!("column_{}", self.columns.len()), data_type)
            .with_part_accepts(Accepts::Any);
        pin.connect(column)?;
        self.columns.push(pin);
        self.encodings.push(encoding);
        Ok(())
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("rows", self.data_type())]
    }
}

impl DataOutputNode for HirPackRows {
    fn data_type(&self) -> DataType {
        packed_rows_type()
    }
}

impl IntoIrNode for HirPackRows {
    fn into_node(self) -> IrNode {
        IrNode::PackRows(self)
    }
}

impl TypedHirNode for HirPackRows {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
