//! Composites over Tables: loading one from a CSV, running work on each of
//! a Table's columns, calling a picked function on each row, and the table
//! operations - keeping a Table's first rows, sorting, filtering, adding
//! another's columns - each built against whatever Table it is placed on. A
//! Table's schema is static per compilation, so what runs per column is
//! unrolled when expanding: one copy of the work per column, each its own
//! DataNodes. An operation choosing rows chooses them once, as indices,
//! then gathers each column at them.

use crate::BoundFunction;
use crate::data_graph::{DataGraph, DataNode, DynOutputNode, ErasedDataNode, TypedDataNode};
use crate::ir::{
    DtnBundle, DtnBundleMember, DtnCall, DtnEmbeddedFile, DtnForEachRow, DtnGatherElements,
    DtnIndicesOfTrue, DtnKeepFirstElements, DtnLoadFile, DtnPairRows, DtnParseCsv, DtnSortOrder,
    IrGraph,
};
use crate::load_file::load_and_decode_dyn;
use crate::pin::{
    InputPin, OutputPin, OutputPinSpec, OutputPins, TypedAtConstruction, same_as_pin,
};
use runtime::operations::prelude::{DataType, DtyBool, DtyBuffer, DtyInteger, DtyPath, DtyText};
use runtime::operations::{UpdateRate, csv_column_ids};
use slots::prelude::{BoolMetadata, IntegerMetadata, TextMetadata, ValueMetadata};
use slots::{
    Accepts, BoolWidth, BoundTypes, Bundle, BundleContract, Encoding, FunctionConstraint,
    FunctionSlot, InputSlot, InputSlotContract, IntWidth, Interface, Member, MemberPath,
    OutputSlot, OutputSlotContract, Produces, Role, SimpleType, SlotId, SlotType, TypeKind,
};
use std::sync::Arc;
use utils::{OptionExt, Result, ResultExt, internal_error, user_error};

/// Loads a Table of the columns `table` declares from a CSV file: reads the
/// file, then parses it (`DtnParseCsv`). With no file picked yet, a Table
/// with no row.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnLoadCsv {
    pub label: Option<String>,
    /// See `DtnLoadFile::content_hash`: without it, a change to the file is
    /// read again with no recompile.
    pub content_hash: Option<u64>,
    pub path: InputPin<DtyPath>,
    /// What parses the file once read, its `bytes` not yet connected.
    parse: DtnParseCsv,
}

impl DtnLoadCsv {
    /// Errs as `DtnParseCsv::new` does.
    pub fn new(table: Bundle) -> Result<Self> {
        Ok(dtn_load_csv_with_pins!({
            label: None,
            content_hash: None,
            parse: DtnParseCsv::new(table)?,
        }))
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DynOutputNode for DtnLoadCsv {
    fn data_type(&self) -> DataType {
        self.parse.data_type()
    }
}

impl TypedDataNode for DtnLoadCsv {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let mut file = DtnLoadFile::new();
        file.content_hash = self.content_hash;
        file.path.connect(self.path.require_producer()?);
        let mut parse = self.parse;
        parse.label = self.label.clone();
        let no_row = {
            let mut header = parse
                .schema()
                .iter()
                .map(|column| csv_column_ids(&column.id, &column.encoding))
                .collect::<Result<Vec<_>>>()?
                .concat()
                .iter()
                .map(SlotId::as_str)
                .collect::<Vec<_>>()
                .join(",");
            header.push('\n');
            let mut graph = DataGraph::new();
            let mut parse = parse.clone();
            parse
                .bytes
                .connect(graph.add_node(DtnEmbeddedFile::new(Arc::new(header.into_bytes()))));
            let table = graph.add_node(parse);
            graph.set_output(table);
            graph
        };
        let data_type = parse.data_type();
        load_and_decode_dyn(
            graph,
            file,
            self.label,
            data_type,
            |graph, bytes| {
                parse.bytes.connect(bytes);
                graph.add_node(parse)
            },
            Box::new(no_row),
        )
    }
}

/// Runs `body` on each column of a Table, a copy of it per column expanded
/// in place, and gathers what each copy made into a Bundle of the same
/// members, by id and role (an FFT per channel is a Table of spectra). The
/// Table's values (a sample rate) are not carried: what a body makes of a
/// column is not sampled at the Table's rate.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnForEachColumn {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    /// Its one input pin takes the column, its one output is what it makes
    /// of it.
    body: Box<dyn ErasedDataNode>,
    /// What `table` holds.
    table_bundle: Bundle,
    /// What it gathers: a member per column.
    gathered: Bundle,
}

impl DtnForEachColumn {
    /// Runs `body` on the columns of `table`, a Bundle whose buffer members
    /// are its columns. Errors on a type that is not a Bundle, or holds no
    /// column, or a `body` that does not take one input and give one output.
    pub fn new(
        table: OutputPin<TypedAtConstruction>,
        body: impl ErasedDataNode + 'static,
    ) -> Result<Self> {
        let table_type = table.data_type();
        let Some(SlotType::Bundle { bundle, .. }) = table_type.as_slot() else {
            return Err(internal_error!(
                "a {table_type} has no columns to run a node on"
            ));
        };
        let [_column_pin] = body.input_pins()[..] else {
            return Err(internal_error!(
                "a node run per column takes the column alone, not {} inputs",
                body.input_pins().len()
            ));
        };
        let [output] = &body.output_pin_specs()[..] else {
            return Err(internal_error!(
                "a node run per column gives one output, not {}",
                body.output_pin_specs().len()
            ));
        };
        let made = output
            .data_type
            .as_slot()
            .cloned()
            .with_internal_context(|| {
                format!("a node run per column gives a {}", output.data_type)
            })?;
        let gathered = bundle
            .columns()
            .map(|column| Member {
                id: column.id.clone(),
                slot_type: made.clone(),
                role: column.role.clone(),
            })
            .collect();
        let gathered = Bundle::new(gathered, bundle.has_shared_extent())
            .context("running a node on each column of a Table")?;
        let table_bundle = bundle.clone();
        let mut table_pin = InputPin::new_typed("table", table_type.clone());
        table_pin.connect(table)?;
        Ok(Self {
            label: None,
            table: table_pin,
            body: Box::new(body),
            table_bundle,
            gathered,
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DynOutputNode for DtnForEachColumn {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::bundle(self.gathered.clone()))
    }
}

impl TypedDataNode for DtnForEachColumn {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let mut gathered = DtnBundle::new(self.gathered.clone());
        gathered.label = self.label.clone();
        for member in self.gathered.members() {
            let column = {
                let mut column = DtnBundleMember::new(self.table_bundle.clone(), &member.id)?;
                column.bundle.connect(table.clone())?;
                graph.add_node(column)
            };
            let mut body = self.body.clone_box();
            if let Some(label) = body.label().map(str::to_owned) {
                body.set_label(format!("{label} ({})", member.id));
            }
            body.input_pins_mut()
                .into_iter()
                .next()
                .internal_context("a node run per column has lost its input")?
                .connect(column)
                .with_context(|| format!("running a node on the column `{}`", member.id))?;
            let made = body.expand_into_dyn(graph)?.output_pin()?;
            gathered.input_pin(member.id.as_str())?.connect(made)?;
        }
        Ok(graph.add_node(gathered))
    }
}

/// Keeps the first `count` rows of a Table, whatever its columns: built
/// against the Table it is placed on, a generic input bound to the type of
/// what is wired into it ([`Self::interface`]), it keeps the first elements
/// of each column (`DtnKeepFirstElements`), carries the table-wide members
/// through as they are, and rebuilds the Table of the same type
/// (`DtnBundle`).
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnKeepFirstRows {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    pub count: InputPin<DtyInteger>,
    /// The Table it is built against.
    table_bundle: Bundle,
}

impl DtnKeepFirstRows {
    /// Built against `table`, the type it is placed on. Errs on a Bundle
    /// that is no Table.
    pub fn new(table: Bundle) -> Result<Self> {
        if !table.has_shared_extent() {
            return Err(internal_error!(
                "the first rows of a Bundle whose members share no length"
            ));
        }
        Ok(Self {
            label: None,
            table: InputPin::new_typed("table", DataType::Slot(SlotType::bundle(table.clone()))),
            count: InputPin::new("count"),
            table_bundle: table,
        })
    }

    /// What it takes and gives as a scene: any Table, generic, and how many
    /// of its rows to keep; the same Table out.
    pub fn interface() -> Result<Interface> {
        let any_table = InputSlotContract::bundle(
            SlotId::new("table")?,
            BundleContract::new(Vec::new(), true)?,
        )
        .generic();
        let kept = OutputSlotContract::same_as(SlotId::new("kept")?, &any_table);
        let mut count = InputSlot::new(InputSlotContract::new(
            SlotId::new("count")?,
            SimpleType::single(TypeKind::Integer),
            Accepts::only(Encoding::Integer(IntWidth::I64)),
        ));
        count.editing_spec = Some(ValueMetadata::Integer(IntegerMetadata {
            default: 10,
            min: Some(0),
            max: None,
            steps: None,
        }));
        Ok(Interface {
            inputs: vec![InputSlot::new(any_table), count],
            outputs: vec![OutputSlot::new(kept)],
            functions: Vec::new(),
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        let produces = SlotType::bundle(self.table_bundle.clone())
            .leaves()
            .into_iter()
            .map(|(path, _)| (path, same_as_pin(&self.table.name)))
            .collect();
        vec![OutputPinSpec::new("kept", self.data_type()).with_produces(produces)]
    }
}

impl DynOutputNode for DtnKeepFirstRows {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::bundle(self.table_bundle.clone()))
    }
}

impl TypedDataNode for DtnKeepFirstRows {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let count = self.count.require_producer()?;
        let bundle = &self.table_bundle;
        table_of(graph, self.label.as_deref(), bundle, |graph, member| {
            let value = member_of(graph, bundle, &table, member)?;
            if member.slot_type.column_type().is_none() {
                return Ok(value);
            }
            let mut first = DtnKeepFirstElements::new(DataType::Slot(member.slot_type.clone()))?;
            first.label = member_label(self.label.as_deref(), member);
            first.buffer.connect(value)?;
            first.count.connect(count);
            Ok(graph.add_node(first))
        })
    }
}

/// Sorts the rows of a Table, whatever its columns, by its column named
/// `key`, ascending or `descending`, stably: built against the Table it is
/// placed on, as `DtnKeepFirstRows` is, it computes the order once
/// (`DtnSortOrder`), then gathers each column in it (`DtnGatherElements`),
/// carrying the table-wide members through. The key is a value, so naming
/// another column sorts again with no recompile.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnSortRows {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    pub key: InputPin<DtyText>,
    pub descending: InputPin<DtyBool>,
    /// The Table it is built against.
    table_bundle: Bundle,
}

impl DtnSortRows {
    /// Built against `table`, the type it is placed on. Errs on a Bundle
    /// that is no Table.
    pub fn new(table: Bundle) -> Result<Self> {
        if !table.has_shared_extent() {
            return Err(internal_error!(
                "the rows of a Bundle whose members share no length are sorted"
            ));
        }
        Ok(Self {
            label: None,
            table: InputPin::new_typed("table", DataType::Slot(SlotType::bundle(table.clone()))),
            key: InputPin::new("key"),
            descending: InputPin::new("descending"),
            table_bundle: table,
        })
    }

    /// What it takes and gives as a scene: any Table, generic, the id of
    /// the column to sort it by and whether descending; the same Table out.
    // TODO(Tables) a dropdown of the bound Table's columns for `key`, once
    // an editing spec can follow what a generic input is bound to: until
    // then the user types the column's id.
    pub fn interface() -> Result<Interface> {
        let table = any_table("table")?;
        let sorted = OutputSlotContract::same_as(SlotId::new("sorted")?, &table);
        let mut key = InputSlot::new(InputSlotContract::new(
            SlotId::new("key")?,
            SimpleType::single(TypeKind::Text),
            Accepts::only(Encoding::Text),
        ));
        key.editing_spec = Some(ValueMetadata::Text(TextMetadata::default()));
        let mut descending = InputSlot::new(InputSlotContract::new(
            SlotId::new("descending")?,
            SimpleType::single(TypeKind::Bool),
            Accepts::only(Encoding::Bool(BoolWidth::Native)),
        ));
        descending.editing_spec = Some(ValueMetadata::Bool(BoolMetadata::default()));
        Ok(Interface {
            inputs: vec![InputSlot::new(table), key, descending],
            outputs: vec![OutputSlot::new(sorted)],
            functions: Vec::new(),
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![same_table_spec(
            "sorted",
            &self.table_bundle,
            &self.table.name,
        )]
    }
}

impl DynOutputNode for DtnSortRows {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::bundle(self.table_bundle.clone()))
    }
}

impl TypedDataNode for DtnSortRows {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let bundle = &self.table_bundle;
        let order = {
            let mut order = DtnSortOrder::new(bundle.clone())?;
            order.label = self.label.clone();
            order.table.connect(table.clone())?;
            order.key.connect(self.key.require_producer()?);
            order
                .descending
                .connect(self.descending.require_producer()?);
            graph.add_node(order)
        };
        table_of(graph, self.label.as_deref(), bundle, |graph, member| {
            let value = member_of(graph, bundle, &table, member)?;
            rows_picked(graph, self.label.as_deref(), member, value, order)
        })
    }
}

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
    table_bundle: Bundle,
}

impl DtnFilterRows {
    /// Built against `table`, the type it is placed on, calling `predicate`.
    /// A user error when the predicate reads what a row lacks, or gives
    /// other than one Bool (`DtnCallOnEachRow::new`).
    pub fn new(table: Bundle, predicate: &BoundFunction) -> Result<Self> {
        let predicate = DtnCallOnEachRow::new(table.clone(), predicate)?;
        match &predicate.output_pin_specs()[..] {
            [passes] if passes.data_type == DataType::column_of(TypeKind::Bool) => {}
            outputs => {
                return Err(user_error!(
                    "a Filter's predicate gives {} outputs, not one Bool",
                    outputs.len()
                )
                .fix("pick a scene giving one Bool"));
            }
        }
        Ok(Self {
            label: None,
            table: InputPin::new_typed("table", DataType::Slot(SlotType::bundle(table.clone()))),
            predicate,
            table_bundle: table,
        })
    }

    /// What it takes and gives as a scene: any Table, generic, and a
    /// predicate picked among the scenes reading a row of it and giving a
    /// Bool; the same Table out.
    pub fn interface() -> Result<Interface> {
        let table = any_table("table")?;
        let kept = OutputSlotContract::same_as(SlotId::new("kept")?, &table);
        let predicate = FunctionSlot::new(
            SlotId::new("predicate")?,
            FunctionConstraint::OnRow {
                table: table.id.clone(),
                gives: vec![SimpleType::single(TypeKind::Bool)],
            },
        );
        Ok(Interface {
            inputs: vec![InputSlot::new(table)],
            outputs: vec![OutputSlot::new(kept)],
            functions: vec![predicate],
        })
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![same_table_spec(
            "kept",
            &self.table_bundle,
            &self.table.name,
        )]
    }
}

impl DynOutputNode for DtnFilterRows {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::bundle(self.table_bundle.clone()))
    }
}

impl TypedDataNode for DtnFilterRows {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let bundle = &self.table_bundle;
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
        table_of(graph, self.label.as_deref(), bundle, |graph, member| {
            let value = member_of(graph, bundle, &table, member)?;
            rows_picked(graph, self.label.as_deref(), member, value, kept_rows)
        })
    }
}

/// Joins two Tables row by row - by their element ids when both have them,
/// else by their index, both then counting as many rows (`DtnPairRows`, the
/// pairing of a UiNode applied to every row) - into a Table of the columns
/// of both, a column of `added` replacing one of `table` with its id
/// (`Bundle::with_columns_of`). Built against the two Tables it is placed
/// on; table-wide members are carried through, `added`'s replacing too.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnAddColumns {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    pub added: InputPin<TypedAtConstruction>,
    table_bundle: Bundle,
    added_bundle: Bundle,
    /// What it outputs: both merged.
    merged: Bundle,
}

impl DtnAddColumns {
    /// Built against `table` and `added`, the types it is placed on. A user
    /// error when the two give two members one archetype part
    /// (`Bundle::with_columns_of`).
    pub fn new(table: Bundle, added: Bundle) -> Result<Self> {
        let merged = table.with_columns_of(&added)?;
        let pin = |name: &str, bundle: &Bundle| {
            InputPin::new_typed(name, DataType::Slot(SlotType::bundle(bundle.clone())))
        };
        Ok(Self {
            label: None,
            table: pin("table", &table),
            added: pin("added", &added),
            table_bundle: table,
            added_bundle: added,
            merged,
        })
    }

    /// What it takes and gives as a scene: two Tables, each generic; the
    /// first with the columns of the second out.
    pub fn interface() -> Result<Interface> {
        let table = any_table("table")?;
        let added = any_table("added")?;
        let merged = OutputSlotContract::columns_added(SlotId::new("merged")?, &table, &added)?;
        Ok(Interface {
            inputs: vec![InputSlot::new(table), InputSlot::new(added)],
            outputs: vec![OutputSlot::new(merged)],
            functions: Vec::new(),
        })
    }

    /// Whether the member `member` of the merged Table is `added`'s.
    fn is_added(&self, member: &SlotId) -> bool {
        self.added_bundle
            .members()
            .iter()
            .any(|added| &added.id == member)
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates:
    // each part produced as the input it comes from received it.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        let produces = SlotType::bundle(self.merged.clone())
            .leaves()
            .into_iter()
            .map(|(path, _)| {
                let from = match path.split_first() {
                    Some((member, _)) if self.is_added(member) => &self.added.name,
                    Some(_) | None => &self.table.name,
                };
                (path, same_as_pin(from))
            })
            .collect();
        vec![OutputPinSpec::new("merged", self.data_type()).with_produces(produces)]
    }
}

impl DynOutputNode for DtnAddColumns {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::bundle(self.merged.clone()))
    }
}

impl TypedDataNode for DtnAddColumns {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let added = self.added.require_producer()?;
        let paired = {
            let mut paired = DtnPairRows::new(vec![
                (self.table.name.clone(), self.table_bundle.clone()),
                (self.added.name.clone(), self.added_bundle.clone()),
            ])?;
            paired.label = self.label.clone();
            for (pin, table) in paired.tables.iter_mut().zip([&table, &added]) {
                pin.connect(table.clone())?;
            }
            graph.add_node(paired)
        };
        let table_rows: OutputPin<DtyBuffer<DtyInteger>> = paired.at(0)?.try_typed()?;
        let added_rows: OutputPin<DtyBuffer<DtyInteger>> = paired.at(1)?.try_typed()?;
        table_of(
            graph,
            self.label.as_deref(),
            &self.merged,
            |graph, member| {
                let (bundle, from, rows) = match self.is_added(&member.id) {
                    true => (&self.added_bundle, &added, added_rows),
                    false => (&self.table_bundle, &table, table_rows),
                };
                let value = member_of(graph, bundle, from, member)?;
                rows_picked(graph, self.label.as_deref(), member, value, rows)
            },
        )
    }
}

/// Any Table, a generic input `id`: bound to the Table wired into it.
fn any_table(id: &str) -> Result<InputSlotContract> {
    Ok(
        InputSlotContract::bundle(SlotId::new(id)?, BundleContract::new(Vec::new(), true)?)
            .generic(),
    )
}

/// An output `name` of the Table of `bundle` received by the input `input`,
/// each of its parts produced as it received it.
fn same_table_spec(name: &str, bundle: &Bundle, input: &str) -> OutputPinSpec {
    let table = SlotType::bundle(bundle.clone());
    let produces = table
        .leaves()
        .into_iter()
        .map(|(path, _)| (path, same_as_pin(input)))
        .collect();
    OutputPinSpec::new(name, DataType::Slot(table)).with_produces(produces)
}

/// A Table of `bundle`, each of its members made by `member` (`DtnBundle`).
fn table_of(
    graph: &mut IrGraph,
    label: Option<&str>,
    bundle: &Bundle,
    mut member: impl FnMut(&mut IrGraph, &Member) -> Result<OutputPin<TypedAtConstruction>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut rebuilt = DtnBundle::new(bundle.clone());
    rebuilt.label = label.map(str::to_owned);
    for each in bundle.members() {
        let made = member(graph, each)?;
        rebuilt.input_pin(each.id.as_str())?.connect(made)?;
    }
    Ok(graph.add_node(rebuilt))
}

/// The member `member` of `table`, a Table of `bundle`.
fn member_of(
    graph: &mut IrGraph,
    bundle: &Bundle,
    table: &OutputPin<TypedAtConstruction>,
    member: &Member,
) -> Result<OutputPin<TypedAtConstruction>> {
    let mut value = DtnBundleMember::new(bundle.clone(), &member.id)?;
    value.bundle.connect(table.clone())?;
    Ok(graph.add_node(value))
}

/// `value`, the member `member` of a Table, at the rows `rows` picks when it
/// is a column (`DtnGatherElements`); a table-wide value as it is.
fn rows_picked(
    graph: &mut IrGraph,
    label: Option<&str>,
    member: &Member,
    value: OutputPin<TypedAtConstruction>,
    rows: OutputPin<DtyBuffer<DtyInteger>>,
) -> Result<OutputPin<TypedAtConstruction>> {
    if member.slot_type.column_type().is_none() {
        return Ok(value);
    }
    let mut gathered = DtnGatherElements::new(DataType::Slot(member.slot_type.clone()))?;
    gathered.label = member_label(label, member);
    gathered.buffer.connect(value)?;
    gathered.indices.connect(rows);
    Ok(graph.add_node(gathered))
}

/// What the DataNodes a composite labeled `label` makes per member are
/// labeled: its label and the member's id.
fn member_label(label: Option<&str>, member: &Member) -> Option<String> {
    label.map(|label| format!("{label} ({})", member.id))
}

/// Calls a function - a scene picked for a function slot - on each row of a
/// Table, built against the Table it is placed on: each input of the
/// function reads the member of the row standing for it, as the implicit map
/// finds one (`SlotType::row_source_for`), and each of its outputs is
/// gathered into a column, its outputs in the function's order. What a
/// Filter tells the rows it keeps with.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnCallOnEachRow {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    /// The call made per row, its arguments reading the row not connected
    /// yet.
    rows: DtnForEachRow,
    /// The names of its arguments reading the row: every input of the
    /// function but those playing an inherited role, which its caller fills.
    reading_rows: Vec<String>,
}

impl DtnCallOnEachRow {
    /// `function` called on each row of `table`. A user error when the
    /// function takes what no member of a row stands for, or gives what a
    /// column cannot hold (`DtnForEachRow::new`).
    pub fn new(table: Bundle, function: &BoundFunction) -> Result<Self> {
        let table_type = SlotType::bundle(table);
        let call = DtnCall::new(
            "on each row",
            &function.interface,
            &BoundTypes::default(),
            function.callee().clone(),
            UpdateRate::EveryFrame,
        )?;
        let reading_rows: Vec<String> = function
            .interface
            .inputs
            .iter()
            .filter(|input| !input.contract.role.as_ref().is_some_and(Role::is_inherited))
            .map(|input| input.contract.id.to_string())
            .collect();
        let per_row = reading_rows
            .iter()
            .map(|name| (name.clone(), table_type.clone()))
            .collect();
        Ok(Self {
            label: None,
            table: InputPin::new_typed("table", DataType::Slot(table_type)),
            rows: DtnForEachRow::new(call, &per_row)?,
            reading_rows,
        })
    }

    /// The columns it gathers, one per output of its function, in order.
    fn columns(&self) -> Result<Bundle> {
        match self.rows.data_type() {
            DataType::Slot(SlotType::Bundle { bundle, .. }) => Ok(bundle),
            other => Err(internal_error!("a call on each row gathers a {other}")),
        }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]`
    // generates: each column made on the CPU, in its fixed encoding.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        let Ok(columns) = self.columns() else {
            return Vec::new();
        };
        columns
            .members()
            .iter()
            .zip(self.rows.columns())
            .map(|(member, encoding)| {
                OutputPinSpec::new(member.id.as_str(), DataType::Slot(member.slot_type.clone()))
                    .with_produces(vec![(MemberPath::root(), Produces::Fixed(*encoding))])
            })
            .collect()
    }
}

impl TypedDataNode for DtnCallOnEachRow {
    type Outputs = Result<OutputPins>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let columns = self.columns()?;
        let mut rows = self.rows;
        if let Some(label) = self.label {
            rows.label = label;
        }
        for name in &self.reading_rows {
            rows.input_pin(name)?.connect(table.clone())?;
        }
        let gathered = graph.add_node(rows);
        let outputs = columns
            .members()
            .iter()
            .map(|member| {
                let column = {
                    let mut column = DtnBundleMember::new(columns.clone(), &member.id)?;
                    column.bundle.connect(gathered.clone())?;
                    graph.add_node(column)
                };
                Ok((member.id.to_string(), column))
            })
            .collect::<Result<_>>()?;
        Ok(OutputPins::new(outputs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DtnAudioInput, DtnConstant, DtnFft, DtnParameterDyn};
    use crate::test_utils::codegen_blocking;
    use runtime::operations::prelude::{Operation, OperationKind};
    use slots::prelude::PathValue;
    use slots::{ChannelRole, Role, SlotId, TypeKind};
    use std::time::Duration;

    /// A 2-channel Table into a per-column FFT: one FFT per column, gathered
    /// into a Bundle of two spectra, each playing its column's role; the
    /// sample rate is left behind.
    #[test]
    fn a_body_runs_once_per_column_into_a_bundle_of_the_same_columns() {
        let channels = [ChannelRole::Left, ChannelRole::Right];
        let mut graph = IrGraph::new();
        let capture = graph
            .add_node(DtnAudioInput::new(&channels, Duration::from_millis(100), None).unwrap());
        let spectra = DtnForEachColumn::new(capture, DtnFft::new(16)).unwrap();
        let spectra = graph.add_node(spectra).unwrap();
        let DataType::Slot(SlotType::Bundle { bundle, .. }) = spectra.data_type() else {
            panic!("per-column work gathers into a Bundle");
        };
        let roles: Vec<_> = bundle
            .members()
            .iter()
            .map(|member| member.role.clone())
            .collect();
        assert_eq!(
            roles,
            [
                Some(Role::Channel(ChannelRole::Left)),
                Some(Role::Channel(ChannelRole::Right))
            ]
        );
        graph.set_output(spectra);

        let function = codegen_blocking(&graph).unwrap().entry_function().clone();
        let ffts = function
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::Fft(_)))
            .count();
        assert_eq!(ffts, 2);
        assert_eq!(function.outputs.len(), 2, "one output per spectrum");
    }

    fn column(id: &str, kind: TypeKind) -> Member {
        Member {
            id: SlotId::new(id).unwrap(),
            slot_type: SlotType::column_of(kind),
            role: None,
        }
    }

    /// The load and both of its cases (the file's rows, no row while no
    /// file is picked) wire up: one output per column, a column of texts
    /// among them.
    #[test]
    fn a_table_loaded_from_a_csv_codegens_to_one_output_per_column() {
        let table = Bundle::table(
            vec![
                column("weight", TypeKind::Number),
                column("count", TypeKind::Integer),
                column("word", TypeKind::Text),
            ],
            vec![],
        )
        .unwrap();
        let mut graph = IrGraph::new();
        let path = graph.add_node(DtnConstant::new(PathValue::new("words.csv")));
        let mut load = DtnLoadCsv::new(table).unwrap();
        load.path.connect(path);
        let load = graph.add_node(load).unwrap();
        graph.set_output(load);

        let function = codegen_blocking(&graph).unwrap().entry_function().clone();
        assert_eq!(function.outputs.len(), 3);
    }

    /// Built against the Table it is placed on: each column is cut, a
    /// table-wide value passes through, and what comes out is a Table of
    /// the same type, one part per member.
    #[test]
    fn the_first_rows_of_any_table_cut_each_column_and_keep_its_values() {
        let rate = Member {
            id: SlotId::new("rate").unwrap(),
            slot_type: SlotType::single(TypeKind::Number),
            role: None,
        };
        let table = Bundle::table(
            vec![
                column("weight", TypeKind::Number),
                column("word", TypeKind::Text),
            ],
            vec![rate],
        )
        .unwrap();
        let table_type = DataType::Slot(SlotType::bundle(table.clone()));
        let mut graph = IrGraph::new();
        let produced = graph.add_node(DtnParameterDyn::new(0, table_type.clone()));
        let mut kept = DtnKeepFirstRows::new(table).unwrap();
        kept.table.connect(produced).unwrap();
        kept.count
            .connect(graph.add_node(DtnConstant::new(slots::prelude::IntegerValue(2))));
        let kept = graph.add_node(kept).unwrap();
        assert_eq!(kept.data_type(), table_type);
        graph.set_output(kept);

        let function = codegen_blocking(&graph).unwrap().entry_function().clone();
        let cuts = function
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::KeepFirstElements(_)))
            .count();
        assert_eq!(cuts, 2, "one per column");
        assert_eq!(function.outputs.len(), 3);
    }

    #[test]
    fn the_interface_of_the_first_rows_is_generic() {
        let interface = DtnKeepFirstRows::interface().unwrap();
        interface.signature().verify().unwrap();
        assert!(interface.is_generic());
    }

    #[test]
    fn a_non_bundle_is_refused() {
        let mut graph = IrGraph::new();
        let not_a_table = graph.add_node(DtnParameterDyn::new(0, DataType::NUMBER_BUFFER));
        assert!(DtnForEachColumn::new(not_a_table, DtnFft::new(16)).is_err());
    }

    /// A Bundle of single values alone (a Table's table-wide values) has no
    /// column to run a DataNode on.
    #[test]
    fn a_bundle_with_no_column_is_refused() {
        let rate = Member {
            id: SlotId::new("rate").unwrap(),
            slot_type: SlotType::single(TypeKind::Number),
            role: None,
        };
        let values = DataType::Slot(SlotType::bundle(Bundle::new(vec![rate], false).unwrap()));
        let mut graph = IrGraph::new();
        let values = graph.add_node(DtnParameterDyn::new(0, values));
        assert!(DtnForEachColumn::new(values, DtnFft::new(16)).is_err());
    }

    /// A function taking the number `x` and giving it doubled, `twice`.
    fn doubling_x() -> BoundFunction {
        let number = SimpleType::single(TypeKind::Number);
        let interface = Interface {
            inputs: vec![InputSlot::new(InputSlotContract::new(
                SlotId::new("x").unwrap(),
                number.clone(),
                Accepts::only(Encoding::Number(slots::FloatWidth::F64)),
            ))],
            outputs: vec![OutputSlot::new(OutputSlotContract::new(
                SlotId::new("twice").unwrap(),
                number,
                Produces::AtRuntime,
            ))],
            functions: Vec::new(),
        };
        let callee = crate::Callee::new("doubling x", Some("doubling x".to_owned()), |_| {
            let mut body = DataGraph::new();
            let x = body.add_node(DtnParameterDyn::new(0, DataType::NUMBER));
            let twice = {
                let mut twice = crate::ir::DtnMathExpression::new("{x} * 2.0");
                twice.input_pin("x").unwrap().connect(x).unwrap();
                body.add_node(twice)
            };
            body.add_output("twice", twice);
            let body: Box<dyn ErasedDataNode> = Box::new(body);
            Box::pin(async move { Ok((body, Vec::new())) })
        });
        BoundFunction::new(Arc::new(interface), callee).unwrap()
    }

    /// A Table of the numbers `x` and `y`, as parameter 0 of `graph`.
    fn x_and_y(graph: &mut DataGraph) -> (Bundle, OutputPin<TypedAtConstruction>) {
        let table = Bundle::table(
            vec![column("x", TypeKind::Number), column("y", TypeKind::Number)],
            vec![],
        )
        .unwrap();
        let table_type = DataType::Slot(SlotType::bundle(table.clone()));
        let parameter = graph.add_node(DtnParameterDyn::new(0, table_type));
        (table, parameter)
    }

    /// The function reads the member of its input's id, once per row, and
    /// its output is a column of what it gave.
    #[test]
    fn a_function_called_on_each_row_gives_a_column_per_output() {
        let mut graph = DataGraph::new();
        let (table, rows) = x_and_y(&mut graph);
        let mut called = DtnCallOnEachRow::new(table, &doubling_x()).unwrap();
        called.table.connect(rows).unwrap();
        let specs = called.output_pin_specs();
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].name, "twice");
        assert_eq!(specs[0].data_type, DataType::NUMBER_BUFFER);
        let twice = graph.add_node(called).output_pin().unwrap();
        graph.set_output(twice);

        let module = crate::test_utils::compile_blocking(Box::new(graph)).unwrap();
        let calls_per_row = module
            .entry_function()
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::ForEachRow(_)))
            .count();
        assert_eq!(calls_per_row, 1);
    }

    /// A row with no member for what the function takes cannot call it.
    #[test]
    fn a_function_reading_a_member_the_rows_lack_is_refused() {
        let table = Bundle::table(vec![column("y", TypeKind::Number)], vec![]).unwrap();
        let refused = DtnCallOnEachRow::new(table, &doubling_x());
        assert_eq!(refused.unwrap_err().kind(), utils::ErrorKind::User);
    }

    /// How many of `graph`'s ops, compiled, are of `kind`.
    fn count_of(graph: DataGraph, kind: OperationKind) -> usize {
        let module = crate::test_utils::compile_blocking(Box::new(graph)).unwrap();
        module
            .entry_function()
            .operations
            .iter()
            .filter(|operation| OperationKind::from(*operation) == kind)
            .count()
    }

    /// A Table of a column `word` of texts and `weight` of numbers, and a
    /// table-wide `rate`.
    fn words() -> Bundle {
        let rate = Member {
            id: SlotId::new("rate").unwrap(),
            slot_type: SlotType::single(TypeKind::Number),
            role: None,
        };
        Bundle::table(
            vec![
                column("word", TypeKind::Text),
                column("weight", TypeKind::Number),
            ],
            vec![rate],
        )
        .unwrap()
    }

    /// The order is computed once, each column gathered in it, the
    /// table-wide value carried: the same Table out.
    #[test]
    fn sorting_any_table_gathers_each_column_in_one_order() {
        let table = words();
        let mut graph = DataGraph::new();
        let rows = graph.add_node(DtnParameterDyn::new(
            0,
            DataType::Slot(SlotType::bundle(table.clone())),
        ));
        let mut sorted = DtnSortRows::new(table.clone()).unwrap();
        sorted.table.connect(rows).unwrap();
        sorted
            .key
            .connect(graph.add_node(DtnConstant::new(slots::prelude::TextValue(
                "weight".to_owned(),
            ))));
        sorted
            .descending
            .connect(graph.add_node(DtnConstant::new(slots::prelude::BoolValue(true))));
        let sorted = graph.add_node(sorted);
        assert_eq!(sorted.data_type(), DataType::Slot(SlotType::bundle(table)));
        graph.set_output(sorted);
        assert_eq!(count_of(graph.clone(), OperationKind::SortOrder), 1);
        assert_eq!(
            count_of(graph, OperationKind::GatherElements),
            2,
            "one per column"
        );
    }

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
        assert_eq!(kept.data_type(), DataType::Slot(SlotType::bundle(table)));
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

    /// The second Table's `x` replaces the first's, its `size` comes after:
    /// the rows are paired once, each column gathered from its own Table.
    #[test]
    fn adding_columns_merges_the_two_tables() {
        let first = Bundle::table(
            vec![column("x", TypeKind::Number), column("y", TypeKind::Number)],
            vec![],
        )
        .unwrap();
        let second = Bundle::table(
            vec![
                column("size", TypeKind::Number),
                column("x", TypeKind::Integer),
            ],
            vec![],
        )
        .unwrap();
        let mut graph = DataGraph::new();
        let parameter = |graph: &mut DataGraph, index, bundle: &Bundle| {
            graph.add_node(DtnParameterDyn::new(
                index,
                DataType::Slot(SlotType::bundle(bundle.clone())),
            ))
        };
        let mut merged = DtnAddColumns::new(first.clone(), second.clone()).unwrap();
        merged
            .table
            .connect(parameter(&mut graph, 0, &first))
            .unwrap();
        merged
            .added
            .connect(parameter(&mut graph, 1, &second))
            .unwrap();
        let merged = graph.add_node(merged);
        let DataType::Slot(SlotType::Bundle { bundle, .. }) = merged.data_type() else {
            panic!("columns are added into a Table");
        };
        let members: Vec<(String, SlotType)> = bundle
            .members()
            .iter()
            .map(|member| (member.id.to_string(), member.slot_type.clone()))
            .collect();
        let column_of = SlotType::column_of;
        assert_eq!(
            members,
            [
                ("x".to_owned(), column_of(TypeKind::Integer)),
                ("y".to_owned(), column_of(TypeKind::Number)),
                ("size".to_owned(), column_of(TypeKind::Number)),
            ]
        );
        graph.set_output(merged);
        assert_eq!(count_of(graph.clone(), OperationKind::PairRows), 1);
        assert_eq!(count_of(graph, OperationKind::GatherElements), 3);
    }

    #[test]
    fn the_interfaces_of_the_table_operations_are_generic() {
        for interface in [
            DtnSortRows::interface().unwrap(),
            DtnFilterRows::interface().unwrap(),
            DtnAddColumns::interface().unwrap(),
        ] {
            interface.signature().verify().unwrap();
            assert!(interface.is_generic());
        }
    }
}
