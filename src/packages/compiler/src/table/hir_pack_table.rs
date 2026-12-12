use super::{TABLE, member_of, rows_picked};
use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{HirConstant, HirPackRows, HirSortOrder, IrGraph, RowLayout};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::{DataType, DtyEnum, SortRuns};
use slots::prelude::{BoolValue, TextValue};
use utils::{OptionExt, Result};

/// The rows of a Table packed into one buffer of 32-bit words as `layout` lays them out, what a
/// ValueFunction reads a Table input through (`RowLayout`): built against `layout`'s Table, it
/// sorts its rows by the member `layout` sorts them by, as `HirSortRows` does (`HirSortOrder`,
/// then each column gathered in that order), and packs each of its columns (`HirPackRows`),
/// recomputed only when one changes, or the space it packs a colour member in (`space`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirPackTable {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
    /// The `ColorSpace` option its members read in a space known only at runtime are packed in:
    /// none when it has none.
    pub space: Option<InputPin<DtyEnum>>,
    layout: RowLayout,
}

impl HirPackTable {
    /// The rows of what `table` gives packed as `layout` lays them out, its colour members read in
    /// a space known only at runtime packed in the `ColorSpace` option `space` gives, if any.
    pub fn of(
        layout: RowLayout,
        table: OutputPin<TypedAtConstruction>,
        space: Option<OutputPin<TypedAtConstruction>>,
    ) -> Result<Self> {
        // Each column packed in the encoding its layout says, whatever it holds.
        let mut table_pin = InputPin::new_typed(TABLE, DataType::Slot(layout.table().slot_type()))
            .with_part_accepts(slots::AcceptedEncodings::Any);
        table_pin.connect(table)?;
        let space = match space {
            Some(space) => {
                let mut pin = InputPin::new("space");
                pin.connect(space)?;
                Some(pin)
            }
            None => None,
        };
        Ok(Self {
            label: None,
            table: table_pin,
            space,
            layout,
        })
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("rows", self.data_type())]
    }
}

impl DataOutputNode for HirPackTable {
    fn data_type(&self) -> DataType {
        DataType::PACKED_ROWS
    }
}

impl TypedHirNode for HirPackTable {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let table_type = self.layout.table();
        let label = self.label.as_deref();
        let order = match self.layout.sorted_member() {
            Some(sorted) => Some({
                // A KeyframeTable's keys are placed by hand: few enough for the frame.
                let mut order = HirSortOrder::new(table_type.clone(), SortRuns::InFrame);
                order.label = self.label.clone();
                order.table.connect(table.clone())?;
                order
                    .key
                    .connect(graph.add_node(HirConstant::new(TextValue(sorted.to_string()))));
                order
                    .descending
                    .connect(graph.add_node(HirConstant::new(BoolValue(false))));
                graph.add_node(order)
            }),
            None => None,
        };
        let mut packed = HirPackRows::new();
        packed.label = self.label.clone();
        for packed_member in &self.layout.members {
            let id = &packed_member.id;
            let member = (table_type.members().iter())
                .find(|member| member.id == *id)
                .with_internal_context(|| format!("the Table packed has no member `{id}`"))?;
            let mut column = member_of(graph, table_type, &table, member)?;
            if let Some(order) = order {
                column = rows_picked(graph, label, member, column, order)?;
            }
            packed.add_column(
                column,
                DataType::Slot(member.slot_type.clone()),
                packed_member.encoding,
            )?;
        }
        if let Some(space) = &self.space {
            let mut pin = InputPin::new("space");
            pin.connect(space.require_producer()?);
            packed.space = Some(pin);
        }
        Ok(graph.add_node(packed))
    }
}
