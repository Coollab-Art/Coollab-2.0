use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{Bundle, ChannelRole, Member, Role, Shape, SimpleType, SlotId, SlotType, TypeKind};
use std::time::Duration;
use utils::Result;

/// Currently reads from the system audio input device. Outputs a channel
/// Table (`audio_table`): one column per channel of its layout, then the
/// sample rate. A source operation (no inputs). See `56-ISF Audio.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnAudioInput {
    pub label: Option<String>,
    /// Length of the audio analysis window.
    pub input_duration: Duration,
    /// How many samples to output (None = all samples from the window).
    pub output_sample_count: Option<u32>,
    /// Its columns, fixed when compiling: a device of another layout is
    /// laid out onto them.
    table: Bundle,
}

impl DtnAudioInput {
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

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

/// The Table of audio in `channels`: a `Buffer<Number>` column per channel,
/// playing its role, and the sample rate, `sample_rate`, for the whole
/// Table.
pub fn audio_table(channels: &[ChannelRole]) -> Result<Bundle> {
    let columns = channels
        .iter()
        .map(|channel| Member {
            id: channel.slot_id(),
            slot_type: SlotType::Simple(SimpleType::shaped(TypeKind::Number, Shape::Buffer)),
            role: Some(Role::Channel(*channel)),
        })
        .collect();
    let sample_rate = Member {
        id: SlotId::new("sample_rate")?,
        slot_type: SlotType::single(TypeKind::Frequency),
        role: None,
    };
    Bundle::table(columns, vec![sample_rate])
}

impl DynOutputNode for DtnAudioInput {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::bundle(self.table.clone()))
    }
}

impl TypedDataNode for DtnAudioInput {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for DtnAudioInput {
    fn into_node(self) -> IrNode {
        IrNode::AudioInput(Box::new(self))
    }
}
