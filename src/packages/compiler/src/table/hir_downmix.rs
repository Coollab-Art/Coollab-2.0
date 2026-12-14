use super::member_of;
use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{HirDownmixColumns, IrGraph};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Bundle, audio_table};
use utils::Result;

/// What one listener hears of the audio role's Table (`HirAudioWindow`), one signal instead of a
/// speaker's each: the average of its channel columns (`HirDownmixColumns`), aligned on their
/// last sample. Its sample rate is the Table's.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirDownmix {
    pub label: Option<String>,
    pub table: InputPin<TypedAtConstruction>,
}

impl Default for HirDownmix {
    fn default() -> Self {
        Self {
            label: None,
            table: InputPin::new_typed(super::TABLE, DataType::Slot(audio_table().slot_type())),
        }
    }
}

impl HirDownmix {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", DataType::NUMBER_BUFFER)]
    }
}

impl TypedHirNode for HirDownmix {
    type Outputs = Result<OutputPin<DtyBuffer<DtyNumber>>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table = self.table.require_producer()?;
        let table_type = Bundle::from(audio_table());
        let columns: Vec<_> = table_type.columns().cloned().collect();
        let mut downmix = HirDownmixColumns::new(columns.len());
        downmix.label = self.label;
        for (pin, column) in downmix.columns.iter_mut().zip(&columns) {
            pin.connect(member_of(graph, &table_type, &table, column)?)?;
        }
        Ok(graph.add_node(downmix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::HirParameterDyn;
    use crate::test_utils::codegen_blocking;
    use runtime::operations::prelude::Operation;

    /// The audio Table of two channels into one downmix of both.
    #[test]
    fn it_averages_every_channel_of_the_table() {
        let mut graph = IrGraph::new();
        let capture = graph.add_node(HirParameterDyn::new(
            0,
            DataType::Slot(audio_table().slot_type()),
        ));
        let mut downmix = HirDownmix::new();
        downmix.table.connect(capture).unwrap();
        let downmixed = graph.add_node(downmix).unwrap();
        graph.set_output(downmixed);

        let function = codegen_blocking(&graph).unwrap().entry_function().clone();
        let downmix = (function.code.operations.iter())
            .find_map(|operation| match operation {
                Operation::Downmix(downmix) => Some(downmix),
                _ => None,
            })
            .unwrap();
        assert_eq!(downmix.columns.len(), audio_table().columns().count());
    }
}
