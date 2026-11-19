//! Composites over a Table's columns. A Table's schema is static per
//! compilation, so what runs per column is unrolled when expanding: one copy
//! of the work per column, each its own nodes.

use crate::data_graph::{DataNode, DynOutputNode, ErasedDataNode, TypedDataNode};
use crate::ir::{DtnBundle, DtnBundleMember, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::DataType;
use slots::{Bundle, Member, SlotType};
use utils::{OptionExt, Result, ResultExt, internal_error};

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
        let mut table_pin = InputPin::new_typed("table", table_type.clone());
        table_pin.connect(table)?;
        Ok(Self {
            label: None,
            table: table_pin,
            body: Box::new(body),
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
        let Some(SlotType::Bundle { bundle, .. }) = self.table.data_type().as_slot().cloned()
        else {
            return Err(internal_error!("a Table pin holds no Bundle"));
        };
        let mut gathered = DtnBundle::new(self.gathered.clone());
        gathered.label = self.label.clone();
        for member in self.gathered.members() {
            let column = {
                let mut column = DtnBundleMember::new(bundle.clone(), &member.id)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DtnAudioInput, DtnFft, DtnParameterDyn};
    use crate::test_utils::codegen_blocking;
    use runtime::operations::prelude::Operation;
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

    #[test]
    fn a_non_bundle_is_refused() {
        let mut graph = IrGraph::new();
        let not_a_table = graph.add_node(DtnParameterDyn::new(0, DataType::NUMBER_BUFFER));
        assert!(DtnForEachColumn::new(not_a_table, DtnFft::new(16)).is_err());
    }

    /// A Bundle of single values alone (a Table's table-wide values) has no
    /// column to run a node on.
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
}
