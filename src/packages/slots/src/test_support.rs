//! The slots the unit tests matching a reader's parameters or a row's columns build.

use crate::{
    AcceptedEncodings, Encoding, InputSlot, InputSlotContract, Interface, LeafType, OutputSlot,
    OutputSlotContract, ProducedEncoding, SlotId, ValueType,
};

pub fn id(text: &str) -> SlotId {
    SlotId::new(text).unwrap()
}

pub fn input(name: &str, value_type: ValueType) -> InputSlot {
    InputSlot::new(InputSlotContract::new(
        id(name),
        LeafType::single(value_type),
        AcceptedEncodings::only(Encoding::Number),
    ))
}

pub fn output(name: &str, leaf: LeafType) -> OutputSlot {
    OutputSlot::new(OutputSlotContract::new(
        id(name),
        leaf,
        ProducedEncoding::AtRuntime,
    ))
}

/// Takes `inputs`, numbers, and gives one Bool.
pub fn predicate(inputs: &[&str]) -> Interface {
    Interface {
        inputs: inputs
            .iter()
            .map(|name| input(name, ValueType::Number))
            .collect(),
        outputs: vec![output("passes", LeafType::single(ValueType::Bool))],
    }
}
