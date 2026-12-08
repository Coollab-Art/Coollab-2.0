use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{AcceptedEncodings, CodeEncoding};
use utils::Result;

/// The rows of a Table's columns packed into one buffer of 32-bit words (`OpPackRows`): each
/// column [`Self::add_column`] adds written in its encoding, the rows in the order they come. What
/// `HirPackTable` expands into.
#[derive(Debug, Clone, Default, HirNode)]
pub struct HirPackRows {
    pub label: Option<String>,
    #[hir_node(pin_in = "column")]
    pub(crate) columns: Vec<PackedColumnSlot>,
    /// The `ColorSpace` option a column packed in a space known only at runtime is packed in.
    pub(crate) space: Option<InputPin<DtyEnum>>,
}

/// A column [`HirPackRows`] packs, and the encoding it packs it in.
#[derive(Debug, Clone)]
pub(crate) struct PackedColumnSlot {
    pub(crate) column: InputPin<TypedAtConstruction>,
    pub(crate) packed: CodeEncoding,
}

impl HirPackRows {
    /// No column yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Packs `column`, of `data_type`, in `packed`, after the columns added before it.
    pub fn add_column(
        &mut self,
        column: OutputPin<TypedAtConstruction>,
        data_type: DataType,
        packed: CodeEncoding,
    ) -> Result<()> {
        let mut pin = InputPin::new_typed(format!("column_{}", self.columns.len()), data_type)
            .with_part_accepts(AcceptedEncodings::Any);
        pin.connect(column)?;
        self.columns.push(PackedColumnSlot {
            column: pin,
            packed,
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
        DataType::PACKED_ROWS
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
