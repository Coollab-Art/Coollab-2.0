use crate::operations::pin::OutputPinRef;
use std::marker::PhantomData;

/// A consumer's typed input. In the generated `RtFunctionDesc` it is always
/// plugged (`from` is concrete); the editable IR uses its own optional pin type.
///
/// Deliberately kept out of `prelude` (unlike the rest of `pin`): compiler-backend's
/// `ir::InputPin` shares the name, and globbing both into one scope makes
/// rust-analyzer report `expected InputPin, found InputPin`. Everyone works with
/// exactly one of the two, so the odd one out spells the module: `input_pin::InputPin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InputPin<T> {
    pub from: OutputPinRef,
    data_type: PhantomData<T>,
}

impl<T> InputPin<T> {
    pub fn new(from: OutputPinRef) -> Self {
        Self {
            from,
            data_type: PhantomData,
        }
    }
}
