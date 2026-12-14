use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{HirBundle, HirLastSamples, IrGraph};
use crate::pin::{InputPin, InputPinGroup, OutputPin, OutputPinSpec, TypedAtConstruction};
use crate::roles::role_input;
use crate::table::member_of;
use runtime::operations::prelude::*;
use slots::{Bundle, InheritedRole, audio_sample_rate_id, audio_table};
use std::time::Duration;
use utils::{OptionExt, Result};

/// The last `duration` of what its caller hears: the audio role's Table, each column the
/// samples of that window, silence before what the driver gave (`HirLastSamples`). Reading the
/// role asks the driver for `duration` at least; where several readers meet, the parameter asks
/// for the longest (`InheritedRole::merged_with`). See `56-ISF Audio.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirAudioWindow {
    pub label: Option<String>,
    /// Private: the role its `audio` pin plays asks for it too.
    duration: Duration,
    /// Plays the audio role, which its graph forwards (`HirGraph::add_node`).
    pub audio: InputPin<TypedAtConstruction>,
}

impl HirAudioWindow {
    pub fn new(duration: Duration) -> Self {
        Self {
            label: None,
            duration,
            audio: role_input(&InheritedRole::Audio { history: duration }),
        }
    }

    pub fn labeled(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

impl DataOutputNode for HirAudioWindow {
    fn data_type(&self) -> DataType {
        DataType::Slot(audio_table().slot_type())
    }
}

impl TypedHirNode for HirAudioWindow {
    type Outputs = Result<OutputPin<TypedAtConstruction>>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let table_type = audio_table();
        let table = self.audio.require_producer()?;
        let sample_rate_id = audio_sample_rate_id();
        let sample_rate_member = (table_type.members().iter())
            .find(|member| member.id == sample_rate_id)
            .internal_context("the audio Table has a sample rate")?;
        let sample_rate = member_of(graph, &table_type, &table, sample_rate_member)?;
        let mut window = HirBundle::new(Bundle::from(table_type.clone()));
        window.label = self.label.clone();
        for column in table_type.columns() {
            let samples = member_of(graph, &table_type, &table, column)?;
            let mut last = HirLastSamples::new(self.duration);
            if let Some(label) = &self.label {
                last = last.labeled(format!("{label} ({})", column.id));
            }
            last.samples.connect(samples)?;
            last.sample_rate.connect(sample_rate.clone())?;
            window
                .input_pin(column.id.as_str())?
                .connect(graph.add_node(last))?;
        }
        window
            .input_pin(sample_rate_member.id.as_str())?
            .connect(sample_rate)?;
        Ok(graph.add_node(window))
    }
}
