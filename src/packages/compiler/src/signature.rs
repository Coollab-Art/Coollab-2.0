use crate::pin::{InputPin, OutputPinSpec, TypedAtConstruction};

/// What a function compiled on its own takes and returns, as pins: each
/// parameter an unwired input pin, carrying its name and the metadata a
/// variable plugged into it starts from (an ISF input's range and default),
/// and its one output. A call to it has these pins (`DtnCall`).
// TODO(PinSemantic) the signature type the pin semantics define, roles
// included, replaces this.
#[derive(Debug, Clone)]
pub struct Signature {
    /// In the order of the function's `GraphInput` slots.
    pub inputs: Vec<InputPin<TypedAtConstruction>>,
    pub output: OutputPinSpec,
}
