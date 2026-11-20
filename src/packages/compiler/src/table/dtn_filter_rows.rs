use super::{DtnCallOnEachRow, TABLE, member_of, rows_picked, same_table_spec, table_of};
use crate::BoundFunction;
use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{DtnIndicesOfTrue, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::{BoundTypes, FunctionConstraint, SimpleType, SlotId, Table, TypeKind};
use utils::{Result, ResultExt};

/// Keeps the rows of a Table, whatever its columns, for which a predicate -
/// a scene picked for its function slot, reading a row and giving a Bool -
/// is true: built against the Table it is placed on, it calls the predicate
/// on each row (`DtnCallOnEachRow`), then gathers each column at the rows
/// it kept (`DtnIndicesOfTrue`, `DtnGatherElements`), carrying the
/// table-wide members through.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnFilterRows {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    /// The predicate called per row, its Table not connected yet.
    predicate: DtnCallOnEachRow,
    /// The Table it is built against.
    table_type: Table,
}

impl DtnFilterRows {
    /// Built against `table`, the type it is placed on, calling `predicate`.
    /// A user error when the predicate does not fit
    /// [`Self::predicate_constraint`].
    pub fn new(table: Table, predicate: &BoundFunction) -> Result<Self> {
        Self::predicate_constraint()?
            .verify_fit(
                &predicate.interface,
                &BoundTypes::binding(SlotId::new(TABLE)?, table.slot_type()),
            )
            .context("its predicate does not fit it")
            .fix("pick a scene reading members of a row and giving one Bool")?;
        Ok(Self {
            label: None,
            table: InputPin::new_typed(TABLE, DataType::Slot(table.slot_type())),
            predicate: DtnCallOnEachRow::new(table.clone(), predicate)?,
            table_type: table,
        })
    }

    /// What its predicate is: called on each row of its input `table`, it
    /// gives one Bool.
    pub fn predicate_constraint() -> Result<FunctionConstraint> {
        Ok(FunctionConstraint::OnRow {
            table: SlotId::new(TABLE)?,
            gives: vec![SimpleType::single(TypeKind::Bool)],
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![same_table_spec("kept", &self.table_type, &self.table.name)]
    }
}

impl DynOutputNode for DtnFilterRows {
    fn data_type(&self) -> DataType {
        DataType::Slot(self.table_type.slot_type())
    }
}

impl TypedDataNode for DtnFilterRows {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let table_type = &self.table_type;
        let kept_rows = {
            let mut predicate = self.predicate;
            predicate.label = self.label.clone();
            predicate.table.connect(table.clone())?;
            let passes = graph.add_node(predicate)?.at(0)?;
            let mut kept_rows = DtnIndicesOfTrue::new();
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
    use crate::data_graph::{DataGraph, ErasedDataNode};
    use crate::ir::{DtnConstant, DtnParameterDyn};
    use crate::table::test_helpers::{count_of, doubling_x, x_and_y};
    use runtime::operations::prelude::OperationKind;
    use slots::{
        Accepts, Encoding, InputSlot, InputSlotContract, Interface, OutputSlot, OutputSlotContract,
        Produces,
    };
    use std::sync::Arc;

    /// A function taking the number `x` and telling whether it is
    /// positive, `passes`.
    fn x_is_positive() -> BoundFunction {
        let interface = Interface {
            inputs: vec![InputSlot::new(InputSlotContract::new(
                SlotId::new("x").unwrap(),
                SimpleType::single(TypeKind::Number),
                Accepts::only(Encoding::Number(slots::FloatWidth::F64)),
            ))],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("passes").unwrap(),
                SimpleType::single(TypeKind::Bool),
                Produces::AtRuntime,
            ))],
            functions: Vec::new(),
        };
        let callee = crate::Callee::new("x is positive", Some("x is positive".to_owned()), |_| {
            let mut body = DataGraph::new();
            let x = body.add_node(DtnParameterDyn::new(0, DataType::NUMBER));
            let passes = {
                let mut passes =
                    crate::ir::DtnCompareNumbers::new(runtime::operations::Comparison::Greater);
                passes.x.connect(x).unwrap();
                passes
                    .y
                    .connect(body.add_node(DtnConstant::new(slots::prelude::NumberValue(0.0))));
                body.add_node(passes)
            };
            body.add_output("passes", passes);
            let body: Box<dyn ErasedDataNode> = Box::new(body);
            Box::pin(async move { Ok((body, Vec::new())) })
        });
        BoundFunction::new(Arc::new(interface), callee).unwrap()
    }

    /// The predicate is called per row, the rows it keeps chosen once, and
    /// each column gathered at them.
    #[test]
    fn filtering_any_table_calls_its_predicate_per_row() {
        let mut graph = DataGraph::new();
        let (table, rows) = x_and_y(&mut graph);
        let mut kept = DtnFilterRows::new(table.clone(), &x_is_positive()).unwrap();
        kept.table.connect(rows).unwrap();
        let kept = graph.add_node(kept);
        assert_eq!(kept.data_type(), DataType::Slot(table.slot_type()));
        graph.set_output(kept);
        assert_eq!(count_of(graph.clone(), OperationKind::ForEachRow), 1);
        assert_eq!(count_of(graph, OperationKind::GatherElements), 2);
    }

    /// A predicate giving no Bool tells no row to keep.
    #[test]
    fn a_predicate_giving_a_number_is_refused() {
        let mut graph = DataGraph::new();
        let (table, _) = x_and_y(&mut graph);
        let refused = DtnFilterRows::new(table, &doubling_x());
        assert_eq!(refused.unwrap_err().kind(), utils::ErrorKind::User);
    }
}
