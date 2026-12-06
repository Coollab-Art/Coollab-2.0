use super::{TABLE, member_of};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{HirPackRows, IrGraph, RowLayout, packed_rows_type};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use utils::{OptionExt, Result};

/// The rows of a Table packed into one buffer of floats as `layout` lays them out, what a
/// ValueFunction reads a Table input through (`RowLayout`): built against `layout`'s Table, it
/// packs each of its columns (`HirPackRows`), recomputed only when one changes.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirPackTable {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    layout: RowLayout,
}

impl HirPackTable {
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

impl DataOutputNode for HirPackTable {
    fn data_type(&self) -> DataType {
        packed_rows_type()
    }
}

impl TypedHirNode for HirPackTable {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let table_type = &self.layout.table;
        let mut packed = HirPackRows::new(self.layout.sorted_by);
        packed.label = self.label;
        for packed_member in &self.layout.members {
            let id = &packed_member.id;
            let member = (table_type.members().iter())
                .find(|member| member.id == *id)
                .with_internal_context(|| format!("the Table packed has no member `{id}`"))?;
            packed.add_column(
                member_of(graph, table_type, &table, member)?,
                DataType::Slot(member.slot_type.clone()),
                packed_member.encoding,
            )?;
        }
        Ok(graph.add_node(packed))
    }
}
