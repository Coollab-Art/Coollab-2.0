use crate::data_graph::{DataNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;

/// What a pool of slots decides from its counters read back at the end of a
/// step (`OpPoolSnapshot`): the capacity it grows to, by how much, whether it
/// finished, and the event of finishing.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpPoolSnapshot, no_default)]
pub struct DtnPoolSnapshot {
    pub label: Option<String>,
    /// Its capacity so far: 0 before it first held a slot.
    pub capacity: InputPin<DtyInteger>,
    /// Its counters read back, at the indices `PoolCounter` names.
    pub counters: InputPin<DtyBuffer<DtyInteger>>,
    /// Whether it had finished at the step before.
    pub was_finished: InputPin<DtyBool>,
    pub initial_capacity: u32,
    /// What a slot takes on the GPU, over every buffer of it.
    pub slot_size_in_bytes: u64,
}

impl DtnPoolSnapshot {
    pub fn new(initial_capacity: u32, slot_size_in_bytes: u64) -> Self {
        Self {
            label: None,
            capacity: InputPin::new("capacity"),
            counters: InputPin::new("counters"),
            was_finished: InputPin::new("was_finished"),
            initial_capacity,
            slot_size_in_bytes,
        }
    }
}

#[derive(StaticOutputs)]
pub struct PoolSnapshotOutputs {
    pub capacity: OutputPin<DtyInteger>,
    /// How many slots it grew by this step.
    pub grown_by: OutputPin<DtyInteger>,
    pub finished: OutputPin<DtyBool>,
    /// Triggered the step it finished.
    pub just_finished: OutputPin<DtyEvent>,
}

impl_ir_node!(boxed DtnPoolSnapshot => outputs PoolSnapshotOutputs, PoolSnapshot);
