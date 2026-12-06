use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode, packed_rows_type};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{AcceptedEncodings, Stored};
use utils::Result;

/// The rows of a Table's columns packed into one buffer of 32-bit words (`OpPackRows`): each
/// column [`Self::add_column`] adds written in its encoding, the rows in the order they come. What
/// `HirPackTable` expands into.
#[derive(Debug, Clone, Default, HirNode)]
pub struct HirPackRows {
    pub label: Option<String>,
    #[hir_node(pin_in = "column")]
    pub(crate) columns: Vec<PackedColumnSlot>,
}

/// A column [`HirPackRows`] packs, and how it stores it.
#[derive(Debug, Clone)]
pub(crate) struct PackedColumnSlot {
    pub(crate) column: InputPin<TypedAtConstruction>,
    pub(crate) stored: Stored,
}

impl HirPackRows {
    /// No column yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Packs `column`, of `data_type`, stored as `stored`, after the columns added before it.
    pub fn add_column(
        &mut self,
        column: OutputPin<TypedAtConstruction>,
        data_type: DataType,
        stored: Stored,
    ) -> Result<()> {
        let mut pin = InputPin::new_typed(format!("column_{}", self.columns.len()), data_type)
            .with_part_accepts(AcceptedEncodings::Any);
        pin.connect(column)?;
        self.columns.push(PackedColumnSlot {
            column: pin,
            stored,
        });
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
