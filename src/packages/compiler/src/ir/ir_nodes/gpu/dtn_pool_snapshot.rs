use crate::data_graph::{DataNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;
use std::num::NonZeroU32;

/// What a pool of slots decides from its counters read back at the end of a
/// frame (`OpPoolSnapshot`): the capacity it grows to, whether it finished,
/// the event of finishing, and the slots it needs.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpPoolSnapshot, no_default)]
pub struct DtnPoolSnapshot {
    pub label: Option<String>,
    /// Its counters read back, at the indices `PoolCounter` names: none
    /// before the first readback landed.
    pub counters: InputPin<DtyOption<DtyBuffer<DtyInteger>>>,
    /// The capacity its frame's steps grew it to.
    pub capacity: InputPin<DtyInteger>,
    /// Every birth presized for up to this frame, modulo 2^32
    /// (`DtnPresizePool`).
    pub births_presized: InputPin<DtyInteger>,
    /// Whether it had finished at the frame before.
    pub was_finished: InputPin<DtyBool>,
    pub initial_capacity: NonZeroU32,
    /// What a slot takes on the GPU, over every buffer of it.
    pub slot_size_in_bytes: u64,
}

impl DtnPoolSnapshot {
    pub fn new(initial_capacity: NonZeroU32, slot_size_in_bytes: u64) -> Self {
        Self {
            label: None,
            counters: InputPin::new("counters"),
            capacity: InputPin::new("capacity"),
            births_presized: InputPin::new("births_presized"),
            was_finished: InputPin::new("was_finished"),
            initial_capacity,
            slot_size_in_bytes,
        }
    }
}

#[derive(StaticOutputs)]
pub struct PoolSnapshotOutputs {
    pub capacity: OutputPin<DtyInteger>,
    pub finished: OutputPin<DtyBool>,
    /// Triggered the frame it finished.
    pub just_finished: OutputPin<DtyEvent>,
    /// An upper bound of the slots it needs: those in use, waiting and
    /// refused when its counters were taken, and every birth presized for
    /// since.
    pub needed: OutputPin<DtyInteger>,
}

impl_ir_node!(boxed DtnPoolSnapshot => outputs PoolSnapshotOutputs, PoolSnapshot);
