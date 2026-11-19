use crate::Callee;
use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{DtnCall, IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use runtime::operations::{AuthoredId, csv_cell_encoding};
use slots::{
    Bundle, Encoding, Member, MemberPath, Produces, RowSource, Shape, SimpleType, SlotId, SlotType,
};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, user_error};

/// A call made once per row - a UiNode applied to every row of a Table
/// wired into an input taking one value (an implicit map). An argument fed
/// a Table, or one of its columns, reads it one row at a time
/// (`SlotType::row_source_for`), the others are shared by every row; each
/// output of its callee is gathered into a column of the Table it outputs.
/// Its callee is compiled once, like a call's, then called per row on the
/// CPU (`OpForEachRow`): one doing GPU work, or outputting an image, is
/// refused, a column of images being undesigned.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnForEachRow {
    pub label: String,
    /// The UiNode applied to every row, if one is: what each row's state is
    /// kept under, as a call's.
    pub placed_by: Option<AuthoredId>,
    callee: Callee,
    /// One per input of its callee, as a `DtnCall`'s, one read per row typed
    /// as what is wired into it.
    arguments: Vec<InputPin<TypedAtConstruction>>,
    /// Per argument, in order: the type its callee takes, and where it reads
    /// its rows when it does.
    argument_reads: Vec<(DataType, Option<RowSource>)>,
    /// What it outputs: a column per output of its callee.
    table: Bundle,
    /// How each column of `table` is stored.
    columns: Vec<Encoding>,
}

impl DtnForEachRow {
    /// Where the argument `argument` of `call` reads its rows when `wired`
    /// is wired into it: `None` for one taking it whole, as a call would.
    /// A user error when it takes one value and `wired` is a Table with no
    /// column for it (`SlotType::row_source_for`).
    pub fn row_source(
        call: &DtnCall,
        argument: &str,
        wired: &SlotType,
    ) -> Result<Option<RowSource>> {
        let Some(pin) = call.arguments().iter().find(|pin| pin.name == argument) else {
            return Ok(None);
        };
        let Some(slot_type) = pin.data_type().as_slot().cloned() else {
            return Ok(None);
        };
        wired.row_source_for(&Member {
            id: SlotId::new(argument)?,
            slot_type,
            role: pin.role.clone(),
        })
    }

    /// `call` made once per row of what `per_row` says is wired into its
    /// arguments reading rows, by name. Refuses a call at a fixed rate, and
    /// an output that is no single value a column holds.
    pub fn new(call: DtnCall, per_row: &BTreeMap<String, SlotType>) -> Result<Self> {
        let mut reads = Vec::new();
        for pin in call.arguments() {
            let read = match per_row.get(&pin.name) {
                Some(wired) => Some(
                    Self::row_source(&call, &pin.name, wired)?.with_internal_context(|| {
                        format!("'{}' is made per row, but reads no row", pin.name)
                    })?,
                ),
                None => None,
            };
            reads.push((pin.data_type(), read));
        }
        let parts = call.into_parts().ok_or_else(|| {
            user_error!("applied to every row, it cannot update at a fixed rate yet")
                .fix("set it to update every frame, or wire single values into it")
        })?;
        let arguments = parts
            .arguments
            .into_iter()
            .map(|pin| match per_row.get(&pin.name) {
                Some(wired) => {
                    let mut per_row = InputPin::new_typed(&pin.name, DataType::Slot(wired.clone()));
                    per_row.label = pin.label;
                    per_row.description = pin.description;
                    per_row
                }
                None => pin,
            })
            .collect();
        let mut members = Vec::new();
        let mut columns = Vec::new();
        for (output, role) in parts.outputs {
            let column = column_of(&output)?;
            columns.push(csv_cell_encoding(&column).with_context(|| {
                format!(
                    "applied to every row, its output '{}' is gathered into a column",
                    output.name
                )
            })?);
            members.push(Member {
                id: SlotId::new(&output.name)?,
                slot_type: SlotType::Simple(column),
                role,
            });
        }
        Ok(Self {
            label: parts.label,
            placed_by: parts.placed_by,
            callee: parts.callee,
            arguments,
            argument_reads: reads,
            table: Bundle::table(members, Vec::new())?,
            columns,
        })
    }

    pub fn callee(&self) -> &Callee {
        &self.callee
    }

    pub(crate) fn arguments(&self) -> &[InputPin<TypedAtConstruction>] {
        &self.arguments
    }

    pub(crate) fn argument_reads(&self) -> &[(DataType, Option<RowSource>)] {
        &self.argument_reads
    }

    pub(crate) fn columns(&self) -> &[Encoding] {
        &self.columns
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]`
    // generates: each column made on the CPU, in its fixed encoding.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        let produces = self
            .table
            .members()
            .iter()
            .zip(&self.columns)
            .map(|(member, encoding)| {
                (
                    MemberPath::root().then(&member.id),
                    Produces::Fixed(*encoding),
                )
            })
            .collect();
        vec![OutputPinSpec::new("rows", self.data_type()).with_produces(produces)]
    }
}

/// The column the output `output` of a call made per row is gathered into:
/// one of its values per row. Refuses an image, and any other output of
/// more than one value.
fn column_of(output: &OutputPinSpec) -> Result<SimpleType> {
    let refused = |what: &str| {
        user_error!(
            "applied to every row, its output '{}' is {what}, which a column of a Table cannot hold yet",
            output.name
        )
        .fix("wire single values into it instead of a table")
    };
    match output.data_type.as_slot() {
        Some(slot_type) if slot_type.is_image() => Err(refused("an image")),
        Some(SlotType::Simple(simple)) if simple.shape() == Shape::Single => {
            Ok(simple.clone().in_shape(Shape::Buffer))
        }
        Some(_) | None => Err(refused(&format!("a {}", output.data_type))),
    }
}

impl DynOutputNode for DtnForEachRow {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::bundle(self.table.clone()))
    }
}

impl TypedDataNode for DtnForEachRow {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnForEachRow {
    fn into_node(self) -> IrNode {
        IrNode::ForEachRow(Box::new(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_graph::{DataGraph, ErasedDataNode};
    use crate::image::flat_color_image;
    use crate::ir::{DtnConstant, DtnImageSize, DtnParameterDyn, DtnSplitImageSize};
    use crate::test_utils::compile_blocking;
    use runtime::operations::UpdateRate;
    use slots::prelude::{ColorValue, ImageSizeValue, NumberValue};
    use slots::{
        Accepts, BoundTypes, FloatWidth, InputSlot, InputSlotContract, Interface, OutputSlot,
        OutputSlotContract, TypeKind,
    };

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn number_input(slot: &str) -> InputSlot {
        InputSlot::new(InputSlotContract::new(
            id(slot),
            SimpleType::single(TypeKind::Number),
            Accepts::List(vec![Encoding::Number(FloatWidth::F64)]),
        ))
    }

    fn output(slot: &str, simple: SimpleType) -> OutputSlot {
        OutputSlot::new(OutputSlotContract::new(
            id(slot),
            simple,
            Produces::AtRuntime,
        ))
    }

    /// Takes the numbers `x` and `y`, and gives them back as they are.
    fn passing_x_and_y() -> (Interface, Box<dyn ErasedDataNode>) {
        let mut body = DataGraph::new();
        for (index, name) in ["x", "y"].into_iter().enumerate() {
            let parameter = body.add_node(DtnParameterDyn::new(index, DataType::NUMBER));
            body.add_output(name, parameter);
        }
        let number = SimpleType::single(TypeKind::Number);
        let interface = Interface {
            inputs: vec![number_input("x"), number_input("y")],
            outputs: vec![output("x", number.clone()), output("y", number)],
            functions: Vec::new(),
        };
        (interface, Box::new(body))
    }

    fn call(interface: &Interface, body: Box<dyn ErasedDataNode>) -> DtnCall {
        let callee = Callee::new("a scene", None, move |_| {
            let body = body.clone_box();
            Box::pin(async move { Ok((body, Vec::new())) })
        });
        DtnCall::new(
            "per row",
            interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )
        .unwrap()
    }

    /// A Table of the numbers `x` and `y`.
    fn table() -> SlotType {
        let column = |name: &str| Member {
            id: id(name),
            slot_type: SlotType::column_of(TypeKind::Number),
            role: None,
        };
        SlotType::bundle(Bundle::table(vec![column("x"), column("y")], vec![]).unwrap())
    }

    /// The op calling the body per row, of the graph's one output.
    fn for_each_row_op(graph: DataGraph) -> Result<OpForEachRow> {
        let module = compile_blocking(Box::new(graph))?;
        module
            .entry_function()
            .operations
            .iter()
            .find_map(|operation| match operation {
                Operation::ForEachRow(op) => Some(op.clone()),
                _ => None,
            })
            .internal_context("no op calls a body per row")
    }

    /// Both inputs fed one Table read one row of it: one table, each its
    /// column, and the Table out has a column per output.
    #[test]
    fn two_inputs_fed_one_table_read_one_row_of_it() {
        let (interface, body) = passing_x_and_y();
        let mut graph = DataGraph::new();
        let rows = graph.add_node(DtnParameterDyn::new(0, DataType::Slot(table())));
        let per_row = BTreeMap::from([("x".to_owned(), table()), ("y".to_owned(), table())]);
        let mut for_each_row = DtnForEachRow::new(call(&interface, body), &per_row).unwrap();
        for input in ["x", "y"] {
            for_each_row
                .input_pin(input)
                .unwrap()
                .connect(rows.clone())
                .unwrap();
        }
        let gathered = graph.add_node(for_each_row);
        assert_eq!(gathered.data_type(), DataType::Slot(table()));
        graph.set_output(gathered);

        let op = for_each_row_op(graph).unwrap();
        assert_eq!(op.tables.len(), 1);
        assert!(
            op.arguments
                .iter()
                .all(|argument| matches!(argument, RowArgument::Row { table: 0, .. }))
        );
        assert_eq!(op.columns.len(), 2);
    }

    /// An input fed one value gives it to every row.
    #[test]
    fn an_input_fed_one_value_is_shared() {
        let (interface, body) = passing_x_and_y();
        let mut graph = DataGraph::new();
        let rows = graph.add_node(DtnParameterDyn::new(0, DataType::Slot(table())));
        let per_row = BTreeMap::from([("x".to_owned(), table())]);
        let mut for_each_row = DtnForEachRow::new(call(&interface, body), &per_row).unwrap();
        for_each_row.input_pin("x").unwrap().connect(rows).unwrap();
        let one = graph.add_node(DtnConstant::new(NumberValue(1.0)));
        for_each_row.input_pin("y").unwrap().connect(one).unwrap();
        let gathered = graph.add_node(for_each_row);
        graph.set_output(gathered);

        let op = for_each_row_op(graph).unwrap();
        assert!(matches!(
            op.arguments[..],
            [RowArgument::Row { .. }, RowArgument::Shared(_)]
        ));
    }

    /// A column of images is undesigned: a scene giving one is not made per
    /// row.
    #[test]
    fn an_image_output_is_refused() {
        let interface = Interface {
            inputs: vec![number_input("x")],
            outputs: vec![output("image", SimpleType::IMAGE)],
            functions: Vec::new(),
        };
        let per_row = BTreeMap::from([("x".to_owned(), table())]);
        let made = DtnForEachRow::new(call(&interface, Box::new(DataGraph::new())), &per_row);
        assert_eq!(made.unwrap_err().kind(), utils::ErrorKind::User);
    }

    /// A body making an image to measure it works on the GPU, which is not
    /// done per row.
    #[test]
    fn a_body_working_on_the_gpu_is_refused() {
        let mut body = DataGraph::new();
        let size = body.add_node(DtnConstant::new(ImageSizeValue(
            utils::ImageSize::new(4, 4).unwrap(),
        )));
        let image = flat_color_image(&mut body, size, ColorValue::BLACK);
        let measured = body.add_node(DtnImageSize::new(image));
        let split = {
            let mut split = DtnSplitImageSize::new();
            split.size.connect(measured);
            body.add_node(split)
        };
        body.add_output("width", split.width);
        let interface = Interface {
            inputs: vec![number_input("x")],
            outputs: vec![output("width", SimpleType::single(TypeKind::Integer))],
            functions: Vec::new(),
        };
        let mut graph = DataGraph::new();
        let rows = graph.add_node(DtnParameterDyn::new(0, DataType::Slot(table())));
        let per_row = BTreeMap::from([("x".to_owned(), table())]);
        let mut for_each_row =
            DtnForEachRow::new(call(&interface, Box::new(body)), &per_row).unwrap();
        for_each_row.input_pin("x").unwrap().connect(rows).unwrap();
        let gathered = graph.add_node(for_each_row);
        graph.set_output(gathered);

        let error = for_each_row_op(graph).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::User);
    }
}
