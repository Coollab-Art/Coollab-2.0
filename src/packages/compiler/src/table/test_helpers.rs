use crate::BoundFunction;
use crate::hir_graph::{ErasedHirNode, HirGraph};
use crate::ir::HirParameterDyn;
use crate::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::{DataType, OperationKind};
use slots::{
    AcceptedEncodings, Encoding, InputSlot, InputSlotContract, Interface, LeafType, Member,
    OutputSlot, OutputSlotContract, ProducedEncoding, SlotId, SlotType, Table, ValueType,
};
use std::sync::Arc;
use utils::Result;

pub(super) fn column(id: &str, value_type: ValueType) -> Member {
    Member {
        id: SlotId::new(id).unwrap(),
        slot_type: SlotType::column_of(value_type),
        role: None,
    }
}

/// A function taking the number `x` and giving it doubled, `twice`, called on the rows of
/// `table`. A user error where `table` has no column for `x`.
pub(super) fn doubling_x(table: &Table) -> Result<BoundFunction> {
    let number = LeafType::single(ValueType::Number);
    let interface = Interface {
        inputs: vec![InputSlot::new(InputSlotContract::new(
            SlotId::new("x").unwrap(),
            number.clone(),
            AcceptedEncodings::only(Encoding::Number),
        ))],
        outputs: vec![OutputSlot::new(OutputSlotContract::new(
            SlotId::new("twice").unwrap(),
            number,
            ProducedEncoding::AtRuntime,
        ))],
    };
    let callee = crate::Callee::new("doubling x", Some("doubling x".to_owned()), |_| {
        let mut body = HirGraph::new();
        let x = body.add_node(HirParameterDyn::new(0, DataType::NUMBER));
        let twice = {
            let mut twice = crate::ir::HirMathExpression::new("{x} * 2.0");
            twice.input_pin("x").unwrap().connect(x).unwrap();
            body.add_node(twice)
        };
        body.add_output("twice", twice);
        let body: Box<dyn ErasedHirNode> = Box::new(body);
        Box::pin(async move { Ok((body, Vec::new())) })
    });
    let rows_read = interface.rows_read(table)?;
    BoundFunction::new(Arc::new(interface), rows_read, callee)
}

/// A Table of the number `x` and the text `label`, as parameter 0 of `graph`.
pub(super) fn x_and_label(graph: &mut HirGraph) -> (Table, OutputPin<TypedAtConstruction>) {
    let table = Table::new(
        vec![
            column("x", ValueType::Number),
            column("label", ValueType::Text),
        ],
        vec![],
    )
    .unwrap();
    let table_type = DataType::Slot(table.slot_type());
    let parameter = graph.add_node(HirParameterDyn::new(0, table_type));
    (table, parameter)
}

/// How many of `graph`'s ops, compiled, are of `kind`.
pub(super) fn count_of(graph: HirGraph, kind: OperationKind) -> usize {
    let executable = crate::test_utils::compile_blocking(Box::new(graph)).unwrap();
    executable
        .entry_function()
        .code
        .operations
        .iter()
        .filter(|operation| OperationKind::from(*operation) == kind)
        .count()
}
