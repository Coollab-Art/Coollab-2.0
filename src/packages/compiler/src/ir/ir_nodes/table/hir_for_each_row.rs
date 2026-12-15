use crate::hir_graph::{DataOutputNode, GraphBuilder, HirNode, TypedHirNode};
use crate::ir::{HirBundleMember, HirCall, IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, OutputPins, TypedAtConstruction};
use crate::role_input;
use runtime::operations::prelude::*;
use slots::{
    Bundle, Held, InheritedRole, Member, MemberPath, ProducedEncoding, Role, RowSource, SlotId,
    Table,
};
use std::collections::BTreeMap;
use utils::{OptionExt, Result, ResultExt, internal_error, unsupported_error};

/// A call made once per row of a Table. An argument fed the Table reads it one row at a time
/// (`slots::RowSource`), the others are shared by every row; each output of its callee is gathered
/// into a column of the Table it outputs. Its callee is compiled once, like a call's, then called
/// per row on the CPU (`OpForEachRow`): one doing GPU work, or outputting an image, is refused, a
/// column of images being undesigned. Its arguments may read the rows of several Tables, paired
/// row by row (`OpForEachRow`), which only the implicit map feeds it, to be restored (the TODO on
/// `slots`' `rows_into_one_value`): a scene called on each row reads one.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirForEachRow {
    /// What the call made per row is labelled: its call's, until set.
    pub label: String,
    /// The call made per row: the UiNode placing it, its callee, and what
    /// its callee takes - one value where a row is read. Its own arguments
    /// stay unwired: `arguments` are wired instead.
    #[hir_node(callees)]
    pub(crate) call: HirCall,
    /// One per argument of `call`, in order.
    #[hir_node(pin_in = "pin")]
    arguments: Vec<RowArgumentPin>,
    /// One per output of its callee, in order.
    columns: Vec<GatheredColumn>,
    /// What it outputs: the Table of `columns`' members.
    table: Table,
}

/// An argument of a call made per row: typed as what is wired into it, a
/// Table or a column where it reads one row at a time.
#[derive(Debug, Clone)]
pub(crate) struct RowArgumentPin {
    pub(crate) pin: InputPin<TypedAtConstruction>,
    pub(crate) row_source: Option<RowSource>,
}

/// A column a call made per row gathers one of its callee's outputs into.
#[derive(Debug, Clone)]
pub(crate) struct GatheredColumn {
    pub(crate) member: Member,
    /// How its values are held (`LeafType::column_storage`).
    pub(crate) held: Held,
}

impl HirForEachRow {
    /// `call` made once per row of `table`, passed into its arguments `rows_read` says read rows,
    /// by id. Refuses a call at a rate of its own - `OpForEachRow` steps each row's call exactly
    /// once - and an output that is no single value a column holds.
    pub fn new(
        call: HirCall,
        table: &Table,
        rows_read: &BTreeMap<SlotId, RowSource>,
    ) -> Result<Self> {
        if !call.updates_every_frame() {
            return Err(unsupported_error!(
                "a scene called on each row updating at a rate of its own"
            )
            .fix("set it to update every frame"));
        }
        // TODO(Compiler) its callee specialized for the code crossing it, as a call's is
        // (`HirCall::expand_crossing`), and a function it returns per row gathered as code.
        if call.crosses_functions() {
            return Err(unsupported_error!(
                "a scene called on each row taking or returning a function"
            )
            .fix("pick a scene of single values"));
        }
        if let Some(id) = rows_read
            .keys()
            .find(|id| !call.arguments().iter().any(|pin| pin.name == id.as_str()))
        {
            return Err(internal_error!(
                "'{id}' reads rows, but the call takes no '{id}'"
            ));
        }
        let arguments = call
            .arguments()
            .iter()
            .map(|argument| {
                let source = rows_read
                    .iter()
                    .find_map(|(id, source)| (id.as_str() == argument.name).then_some(*source));
                let Some(source) = source else {
                    return RowArgumentPin {
                        pin: argument.clone(),
                        row_source: None,
                    };
                };
                // TODO(Slots) each row read as its argument accepts
                // (`argument.accepts`), converted from its column's encoding.
                let mut pin =
                    InputPin::new_typed(&argument.name, DataType::Slot(table.slot_type()))
                        .with_part_accepts(slots::AcceptedEncodings::Any);
                pin.label = argument.label.clone();
                pin.description = argument.description.clone();
                RowArgumentPin {
                    pin,
                    row_source: Some(source),
                }
            })
            .collect();
        let columns = call
            .output_pin_specs()
            .into_iter()
            .zip(call.output_roles())
            .map(|(output, role)| gathered_column(&output, role.clone()))
            .collect::<Result<Vec<_>>>()?;
        let table = Table::new(
            columns.iter().map(|column| column.member.clone()).collect(),
            Vec::new(),
        )?;
        Ok(Self {
            label: call.label.clone(),
            call,
            arguments,
            columns,
            table,
        })
    }

    pub(crate) fn arguments(&self) -> &[RowArgumentPin] {
        &self.arguments
    }

    /// Passes `role`, which `producer` gives, to every row's call: a role its callee compiled to
    /// read beyond what it passes - after its other arguments where its interface does not list
    /// it, through the argument playing it shorter (an audio window) where it does.
    pub(crate) fn pass_role(
        &mut self,
        role: &InheritedRole,
        producer: OutputPin<TypedAtConstruction>,
    ) -> Result<()> {
        if self.call.widen_role_argument(role).is_some() {
            let argument = (self.arguments.iter_mut())
                .find(|argument| argument.pin.plays(role))
                .with_internal_context(|| {
                    format!("a call made per row has no pin of the {role} role its call passes")
                })?;
            argument.pin.role = Some(Role::Inherited(role.clone()));
            return argument.pin.connect(producer);
        }
        self.call.add_role_argument(role);
        let mut pin = role_input(role);
        pin.connect(producer)?;
        self.arguments.push(RowArgumentPin {
            pin,
            row_source: None,
        });
        Ok(())
    }

    pub(crate) fn columns(&self) -> &[GatheredColumn] {
        &self.columns
    }

    /// Added to `graph`, each column of the Table it gathers an output of its
    /// own, named as the callee's output it gathers: what a call made per
    /// row gives its readers.
    pub fn add_split(self, graph: &mut impl GraphBuilder) -> Result<OutputPins> {
        let table = self.table.clone();
        let gathered = graph.add_dyn_node(self);
        let columns = table
            .members()
            .iter()
            .map(|member| {
                let mut column = HirBundleMember::new(Bundle::clone(&table), &member.id)?;
                column.bundle.connect(gathered.clone())?;
                Ok((member.id.to_string(), graph.add_dyn_node(column)))
            })
            .collect::<Result<_>>()?;
        Ok(OutputPins::new(columns))
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]`
    // generates: each column made on the CPU, in its fixed encoding.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        let produces = self
            .columns
            .iter()
            .map(|column| {
                (
                    MemberPath::root().then(&column.member.id),
                    ProducedEncoding::Fixed(column.held),
                )
            })
            .collect();
        vec![OutputPinSpec::new("rows", self.data_type()).with_produces(produces)]
    }
}

/// The column the output `output`, playing `role`, of a call made per row
/// is gathered into (`SlotType::gathered_into_column`).
fn gathered_column(output: &OutputPinSpec, role: Option<slots::Role>) -> Result<GatheredColumn> {
    let id = SlotId::new(&output.name)?;
    let slot_type = output
        .pin_type
        .as_data_slot()
        .with_internal_context(|| format!("the call's output '{id}' is a {}", output.pin_type))?;
    let column = slot_type.gathered_into_column(&id)?;
    let held = column.column_storage().with_context(|| {
        format!("called on each row, its output '{id}' is gathered into a column")
    })?;
    Ok(GatheredColumn {
        member: Member {
            id,
            slot_type: slots::SlotType::Leaf(column),
            role,
        },
        held,
    })
}

impl DataOutputNode for HirForEachRow {
    fn data_type(&self) -> DataType {
        DataType::Slot(self.table.slot_type())
    }
}

impl TypedHirNode for HirForEachRow {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirForEachRow {
    fn into_node(self) -> IrNode {
        IrNode::ForEachRow(Box::new(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Callee;
    use crate::hir_graph::{ErasedHirNode, HirGraph};
    use crate::image::flat_color_image;
    use crate::ir::{HirConstant, HirImageSize, HirParameterDyn, HirSplitImageSize, UpdateRate};
    use crate::pin::InputPinGroup;
    use crate::test_utils::compile_blocking;
    use slots::prelude::{ColorValue, ImageSizeValue, NumberValue};
    use slots::{
        AcceptedEncodings, BoundTypes, Encoding, InputSlot, InputSlotContract, Interface, LeafType,
        OutputSlot, OutputSlotContract, SlotType, ValueType,
    };

    fn id(text: &str) -> SlotId {
        SlotId::new(text).unwrap()
    }

    fn number_input(slot: &str) -> InputSlot {
        InputSlot::new(InputSlotContract::new(
            id(slot),
            LeafType::single(ValueType::Number),
            AcceptedEncodings::only(Encoding::Number),
        ))
    }

    fn output(slot: &str, leaf: LeafType) -> OutputSlot {
        OutputSlot::new(OutputSlotContract::new(
            id(slot),
            leaf,
            ProducedEncoding::AtRuntime,
        ))
    }

    /// Takes the numbers `x` and `y`, and gives them back as they are.
    fn passing_x_and_y() -> (Interface, Box<dyn ErasedHirNode>) {
        let mut body = HirGraph::new();
        for (index, name) in ["x", "y"].into_iter().enumerate() {
            let parameter = body.add_node(HirParameterDyn::new(index, DataType::NUMBER));
            body.add_output(name, parameter);
        }
        let number = LeafType::single(ValueType::Number);
        let interface = Interface {
            inputs: vec![number_input("x"), number_input("y")],
            outputs: vec![output("x", number.clone()), output("y", number)],
        };
        (interface, Box::new(body))
    }

    fn call(interface: &Interface, body: Box<dyn ErasedHirNode>) -> HirCall {
        let callee = Callee::new("a scene", None, move |_| {
            let body = body.clone_box();
            Box::pin(async move { Ok((body, Vec::new())) })
        });
        HirCall::new(
            "per row",
            interface,
            &BoundTypes::default(),
            callee,
            UpdateRate::EveryFrame,
        )
        .unwrap()
    }

    /// A Table of the numbers `x` and `y`.
    fn table() -> Table {
        let column = |name: &str| Member {
            id: id(name),
            slot_type: SlotType::column_of(ValueType::Number),
            role: None,
        };
        Table::new(vec![column("x"), column("y")], vec![]).unwrap()
    }

    /// The inputs `reading` each reading the column of their id in a [`table`] wired into it.
    fn rows_read(reading: &[&str]) -> BTreeMap<SlotId, RowSource> {
        let columns = table();
        reading
            .iter()
            .map(|name| {
                let source = RowSource {
                    column_leaf: columns.leaf_range(&id(name)).unwrap().start,
                    element_ids_leaf: None,
                };
                (id(name), source)
            })
            .collect()
    }

    /// The op calling the body per row, of the graph's one output.
    fn for_each_row_op(graph: HirGraph) -> Result<OpForEachRow> {
        let executable = compile_blocking(Box::new(graph))?;
        executable
            .entry_function()
            .code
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
        let mut graph = HirGraph::new();
        let rows = graph.add_node(HirParameterDyn::new(0, DataType::Slot(table().slot_type())));
        let per_row = rows_read(&["x", "y"]);
        let mut for_each_row =
            HirForEachRow::new(call(&interface, body), &table(), &per_row).unwrap();
        for input in ["x", "y"] {
            for_each_row
                .input_pin(input)
                .unwrap()
                .connect(rows.clone())
                .unwrap();
        }
        let gathered = graph.add_node(for_each_row);
        assert_eq!(
            gathered.pin_type(),
            DataType::Slot(table().slot_type()).into()
        );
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
        let mut graph = HirGraph::new();
        let rows = graph.add_node(HirParameterDyn::new(0, DataType::Slot(table().slot_type())));
        let per_row = rows_read(&["x"]);
        let mut for_each_row =
            HirForEachRow::new(call(&interface, body), &table(), &per_row).unwrap();
        for_each_row.input_pin("x").unwrap().connect(rows).unwrap();
        let one = graph.add_node(HirConstant::new(NumberValue(1.0)));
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
            outputs: vec![output("image", LeafType::RADIANCE_IMAGE)],
        };
        let per_row = rows_read(&["x"]);
        let made = HirForEachRow::new(
            call(&interface, Box::new(HirGraph::new())),
            &table(),
            &per_row,
        );
        assert_eq!(made.unwrap_err().kind(), utils::ErrorKind::Unsupported);
    }

    /// A body making an image to measure it works on the GPU, which is not
    /// done per row.
    #[test]
    fn a_body_working_on_the_gpu_is_refused() {
        let mut body = HirGraph::new();
        let size = body.add_node(HirConstant::new(ImageSizeValue(
            utils::ImageSize::new(4, 4).unwrap(),
        )));
        let image = flat_color_image(&mut body, size, ColorValue::BLACK);
        let measured = body.add_node(HirImageSize::new(image));
        let split = {
            let mut split = HirSplitImageSize::new();
            split.size.connect(measured);
            body.add_node(split)
        };
        body.add_output("width", split.width);
        let interface = Interface {
            inputs: vec![number_input("x")],
            outputs: vec![output("width", LeafType::single(ValueType::Integer))],
        };
        let mut graph = HirGraph::new();
        let rows = graph.add_node(HirParameterDyn::new(0, DataType::Slot(table().slot_type())));
        let per_row = rows_read(&["x"]);
        let mut for_each_row =
            HirForEachRow::new(call(&interface, Box::new(body)), &table(), &per_row).unwrap();
        for_each_row.input_pin("x").unwrap().connect(rows).unwrap();
        let gathered = graph.add_node(for_each_row);
        graph.set_output(gathered);

        let error = for_each_row_op(graph).unwrap_err();
        assert_eq!(error.kind(), utils::ErrorKind::Unsupported);
    }
}
