use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, PinType, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{ChannelRole, Member, Role, SlotId, SlotType, Table, ValueType};
use std::time::Duration;
use utils::Result;

/// Currently reads from the system audio input device. Outputs a channel
/// Table (`audio_table`): one column per channel of its layout, then the
/// sample rate. A source operation (no inputs). See `56-ISF Audio.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirAudioInput {
    pub label: Option<String>,
    /// Length of the audio analysis window.
    pub input_duration: Duration,
    /// How many samples to output (None = all samples from the window).
    pub output_sample_count: Option<u32>,
    /// Its columns, fixed when compiling: a device of another layout is
    /// laid out onto them.
    table: Table,
}

impl HirAudioInput {
    /// Errors on no channel, or one listed twice.
    pub fn new(
        channels: &[ChannelRole],
        input_duration: Duration,
        output_sample_count: Option<u32>,
    ) -> Result<Self> {
        Ok(Self {
            label: None,
            input_duration,
            output_sample_count,
            table: audio_table(channels)?,
        })
    }

    /// The channel each column feeds, in the Table's order.
    pub fn channels(&self) -> Vec<ChannelRole> {
        self.table
            .columns()
            .filter_map(|column| match column.role {
                Some(Role::Channel(channel)) => Some(channel),
                _ => None,
            })
            .collect()
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.pin_type())]
    }
}

/// The Table of audio in `channels`: a `Buffer<Number>` column per channel,
/// playing its role, and the sample rate, `sample_rate`, for the whole
/// Table.
pub fn audio_table(channels: &[ChannelRole]) -> Result<Table> {
    let columns = channels
        .iter()
        .map(|channel| Member {
            id: channel.slot_id(),
            slot_type: SlotType::column_of(ValueType::Number),
            role: Some(Role::Channel(*channel)),
        })
        .collect();
    let sample_rate = Member {
        id: SlotId::new("sample_rate")?,
        slot_type: SlotType::single(ValueType::Frequency),
        role: None,
    };
    Table::new(columns, vec![sample_rate])
}

impl DynOutputNode for HirAudioInput {
    fn pin_type(&self) -> PinType {
        DataType::Slot(self.table.slot_type()).into()
    }
}

impl TypedHirNode for HirAudioInput {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirAudioInput {
    fn into_node(self) -> IrNode {
        IrNode::AudioInput(Box::new(self))
    }
}
