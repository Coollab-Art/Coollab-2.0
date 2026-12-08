use super::{HirCallOnEachRow, TABLE, member_of, rows_picked, same_table_spec, table_of};
use crate::BoundFunction;
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{HirIndicesOfTrue, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::{
    AcceptedEncodings, BoundTypes, Encoding, InputSlotContract, LeafType, SlotId, Table, ValueType,
};
use utils::{Result, ResultExt};

/// Keeps the rows of a Table, whatever its columns, for which a predicate -
/// a scene fed to its input `predicate`, reading a row and giving a Bool -
/// is true: built against the Table it is placed on, it calls the predicate
/// on each row (`HirCallOnEachRow`), then gathers each column at the rows
/// it kept (`HirIndicesOfTrue`, `HirGatherElements`), carrying the
/// table-wide members through.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirFilterRows {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    /// The predicate called per row, its Table not connected yet.
    #[hir_node(callees)]
    predicate: HirCallOnEachRow,
    /// The Table it is built against.
    table_type: Table,
}

impl HirFilterRows {
    /// Built against `table`, the type it is placed on, calling `predicate`.
    /// A user error when the predicate does not fit
    /// [`Self::predicate_input`].
    pub fn new(table: Table, predicate: &BoundFunction) -> Result<Self> {
        Self::predicate_input()?
            .bound_types_called_on_rows(
                &predicate.interface,
                &BoundTypes::binding(SlotId::new(TABLE)?, table.slot_type()),
            )
            .context("its predicate does not fit it")
            .fix("pick a scene reading values of a row and giving one Bool")?;
        Ok(Self {
            label: None,
            table: InputPin::new_typed(TABLE, DataType::Slot(table.slot_type())),
            predicate: HirCallOnEachRow::new(table.clone(), predicate)?,
            table_type: table,
        })
    }

    /// Its input taking the predicate: a scene called on each row of its
    /// input `table`, giving one Bool - a function of the Table's columns.
    // TODO(Compiler) a compute pass evaluating the predicate's code over the rows, another
    // carrier of the same leaf (step 10): called per row on the CPU, it is carried as Data.
    pub fn predicate_input() -> Result<InputSlotContract> {
        Ok(InputSlotContract::new(
            SlotId::new("predicate")?,
            LeafType::single(ValueType::Bool),
            AcceptedEncodings::only(Encoding::Bool),
        )
        .called_on_rows_of(SlotId::new(TABLE)?))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![same_table_spec("kept", &self.table_type, &self.table.name)]
    }
}

impl DataOutputNode for HirFilterRows {
    fn data_type(&self) -> DataType {
        DataType::Slot(self.table_type.slot_type())
    }
}

impl TypedHirNode for HirFilterRows {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let table_type = &self.table_type;
        let kept_rows = {
            let mut predicate = self.predicate;
            predicate.label = self.label.clone();
            predicate.table.connect(table.clone())?;
            let passes = graph.add_node(predicate)?.at(0)?;
            let mut kept_rows = HirIndicesOfTrue::new();
            kept_rows.label = self.label.clone();
            kept_rows.mask.connect(passes)?;
            graph.add_node(kept_rows)
        };
        table_of(graph, self.label.as_deref(), table_type, |graph, member| {
            let value = member_of(graph, table_type, &table, member)?;
            rows_picked(graph, self.label.as_deref(), member, value, kept_rows)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir_graph::{ErasedHirNode, HirGraph};
    use crate::ir::{HirConstant, HirParameterDyn};
    use crate::table::test_helpers::{count_of, doubling_x, x_and_label};
    use runtime::operations::prelude::OperationKind;
    use slots::{InputSlot, Interface, OutputSlot, OutputSlotContract, ProducedEncoding};
    use std::sync::Arc;

    /// A function taking the number `x` and telling whether it is
    /// positive, `passes`.
    fn x_is_positive() -> BoundFunction {
        let interface = Interface {
            inputs: vec![InputSlot::new(InputSlotContract::new(
                SlotId::new("x").unwrap(),
                LeafType::single(ValueType::Number),
                AcceptedEncodings::only(Encoding::Number),
            ))],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("passes").unwrap(),
                LeafType::single(ValueType::Bool),
                ProducedEncoding::AtRuntime,
            ))],
        };
        let callee = crate::Callee::new("x is positive", Some("x is positive".to_owned()), |_| {
            let mut body = HirGraph::new();
            let x = body.add_node(HirParameterDyn::new(0, DataType::NUMBER));
            let passes = {
                let mut passes =
                    crate::ir::HirCompareNumbers::new(runtime::operations::Comparison::Greater);
                passes.x.connect(x).unwrap();
                passes
                    .y
                    .connect(body.add_node(HirConstant::new(slots::prelude::NumberValue(0.0))));
                body.add_node(passes)
            };
            body.add_output("passes", passes);
            let body: Box<dyn ErasedHirNode> = Box::new(body);
            Box::pin(async move { Ok((body, Vec::new())) })
        });
        BoundFunction::new(Arc::new(interface), callee).unwrap()
    }

    /// The predicate is called per row, the rows it keeps chosen once, and
    /// each column gathered at them.
    #[test]
    fn filtering_any_table_calls_its_predicate_per_row() {
        let mut graph = HirGraph::new();
        let (table, rows) = x_and_label(&mut graph);
        let mut kept = HirFilterRows::new(table.clone(), &x_is_positive()).unwrap();
        kept.table.connect(rows).unwrap();
        let kept = graph.add_node(kept);
        assert_eq!(kept.pin_type(), DataType::Slot(table.slot_type()).into());
        graph.set_output(kept);
        assert_eq!(count_of(graph.clone(), OperationKind::ForEachRow), 1);
        assert_eq!(count_of(graph, OperationKind::GatherElements), 2);
    }

    /// A predicate giving no Bool tells no row to keep.
    #[test]
    fn a_predicate_giving_a_number_is_refused() {
        let mut graph = HirGraph::new();
        let (table, _) = x_and_label(&mut graph);
        let refused = HirFilterRows::new(table, &doubling_x());
        assert_eq!(refused.unwrap_err().kind(), utils::ErrorKind::User);
    }
}
