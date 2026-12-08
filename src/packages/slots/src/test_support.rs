//! The slots the unit tests matching a reader's parameters or a row's columns build.

use crate::{
    AcceptedEncodings, Encoding, InputSlot, InputSlotContract, Interface, LeafType, OutputSlot,
    OutputSlotContract, ProducedEncoding, SlotId, ValueType,
};

pub fn id(text: &str) -> SlotId {
    SlotId::new(text).unwrap()
}

/// An input of one value of `value_type`, of data.
pub fn input(name: &str, value_type: ValueType) -> InputSlot {
    InputSlot::new(InputSlotContract::new(
        id(name),
        LeafType::single(value_type),
        AcceptedEncodings::only(Encoding::of_cpu_value(value_type).unwrap()),
    ))
}

/// An input of `slot_type` its code reads, a Brick's.
pub fn code_input(name: &str, slot_type: LeafType) -> InputSlotContract {
    let encoding = Encoding::of_cpu_value(*slot_type.value_type()).unwrap();
    InputSlotContract::read_by_code(id(name), slot_type, encoding)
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
