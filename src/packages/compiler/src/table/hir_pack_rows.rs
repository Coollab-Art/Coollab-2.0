use super::{TABLE, member_of};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{HirPackColumns, IrGraph, RowLayout, packed_rows_type};
use crate::pin::{InputPin, InputPinGroup, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use utils::{OptionExt, Result};

/// The rows of a Table packed into one buffer of floats as `layout` lays them out, what a
/// ValueFunction reads a Table input through (`RowLayout`): built against `layout`'s Table, it
/// packs each of its columns (`HirPackColumns`), recomputed only when one changes.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirPackRows {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    layout: RowLayout,
}

impl HirPackRows {
    pub fn new(layout: RowLayout) -> Self {
        Self {
            label: None,
            table: InputPin::new_typed(TABLE, DataType::Slot(layout.table.slot_type())),
            layout,
        }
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

impl TypedHirNode for HirPackRows {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let table_type = &self.layout.table;
        let mut columns = Vec::with_capacity(self.layout.members.len());
        let mut types = Vec::with_capacity(self.layout.members.len());
        for packed in &self.layout.members {
            let id = &packed.id;
            let member = (table_type.members().iter())
                .find(|member| member.id == *id)
                .with_internal_context(|| format!("the Table packed has no member `{id}`"))?;
            types.push(DataType::Slot(member.slot_type.clone()));
            columns.push(member_of(graph, table_type, &table, member)?);
        }
        let mut packed = HirPackColumns::new(types, self.layout.encodings(), self.layout.sorted_by);
        packed.label = self.label;
        for (index, column) in columns.into_iter().enumerate() {
            packed
                .input_pin(&format!("column_{index}"))?
                .connect(column)?;
        }
        Ok(graph.add_node(packed))
    }
}
