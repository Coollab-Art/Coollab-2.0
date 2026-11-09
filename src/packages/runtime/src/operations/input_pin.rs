use crate::operations::pin::OutputPinRef;
use std::marker::PhantomData;

/// A consumer's typed input. In the generated `Function` it is always
/// plugged (`from` is concrete); the editable IR uses its own optional pin type.
///
/// Deliberately kept out of `prelude` (unlike the rest of `pin`): compiler's
/// `ir::InputPin` shares the name, and globbing both into one scope makes
/// rust-analyzer report `expected InputPin, found InputPin`. Everyone works with
/// exactly one of the two, so the odd one out spells the module: `input_pin::InputPin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputPin<T> {
    pub from: OutputPinRef,
    data_type: PhantomData<T>,
}

/// Hashes nothing: a pin is an address, not content. An op's hash is its
/// configuration; what the pin is plugged into enters a cache key through
/// the producer's key, which the op's chains (`graph/key_pass.rs`), and a
/// function's id through `Function`'s `Hash`.
impl<T> std::hash::Hash for InputPin<T> {
    fn hash<H: std::hash::Hasher>(&self, _hasher: &mut H) {
        let InputPin {
            from: _,
            data_type: _,
        } = self;
    }
}

impl<T> InputPin<T> {
    pub fn new(from: OutputPinRef) -> Self {
        Self {
            from,
            data_type: PhantomData,
        }
    }
}

/// An input whose data type is only known when the op is built - an
/// `OpConvert`'s source, a uniform field: an [`InputPin`] without the type
/// parameter, read with `GpuContext::resolve_value`. An op never holds a bare
/// `OutputPinRef`, so its derived `Hash` never keys on an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UntypedInputPin {
    pub from: OutputPinRef,
}

/// Hashes nothing, like [`InputPin`].
impl std::hash::Hash for UntypedInputPin {
    fn hash<H: std::hash::Hasher>(&self, _hasher: &mut H) {
        let UntypedInputPin { from: _ } = self;
    }
}

/// What an op reads: every pin's producer, in field order. Derived
/// (`#[derive(InputPins)]`) rather than listed by hand, so a pin cannot be
/// left out of the op's key.
pub trait InputPins {
    fn push_inputs(&self, inputs: &mut Vec<OutputPinRef>);

    fn inputs(&self) -> Vec<OutputPinRef> {
        let mut inputs = Vec::new();
        self.push_inputs(&mut inputs);
        inputs
    }
}

impl<T> InputPins for InputPin<T> {
    fn push_inputs(&self, inputs: &mut Vec<OutputPinRef>) {
        inputs.push(self.from);
    }
}

impl InputPins for UntypedInputPin {
    fn push_inputs(&self, inputs: &mut Vec<OutputPinRef>) {
        inputs.push(self.from);
    }
}

impl<Pins: InputPins> InputPins for Option<Pins> {
    fn push_inputs(&self, inputs: &mut Vec<OutputPinRef>) {
        if let Some(pins) = self {
            pins.push_inputs(inputs);
        }
    }
}

impl<Pins: InputPins> InputPins for Vec<Pins> {
    fn push_inputs(&self, inputs: &mut Vec<OutputPinRef>) {
        for pins in self {
            pins.push_inputs(inputs);
        }
    }
}

impl<Pins: InputPins> InputPins for Box<Pins> {
    fn push_inputs(&self, inputs: &mut Vec<OutputPinRef>) {
        Pins::push_inputs(self, inputs);
    }
}
