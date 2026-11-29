use crate::graph::{Key, KeyHasher};
use crate::operations::pin::Operand;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

/// A consumer's typed input. In the generated `DataFunction` it is always
/// plugged (`from` is concrete); the editable IR uses its own optional pin type.
///
/// Deliberately kept out of `prelude` (unlike the rest of `pin`): compiler's
/// `ir::InputPin` shares the name, and globbing both into one scope makes
/// rust-analyzer report `expected InputPin, found InputPin`. Everyone works with
/// exactly one of the two, so the odd one out spells the module: `input_pin::InputPin`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputPin<T> {
    pub from: Operand,
    data_type: PhantomData<T>,
}

/// Hashes nothing: a pin is an address, not content. What the pin is plugged
/// into enters a cache key through the producer's key, which the op's
/// chains (`graph/keying.rs`), and a function's id through `DataFunction`'s
/// `Hash`.
impl<T> std::hash::Hash for InputPin<T> {
    fn hash<H: std::hash::Hasher>(&self, _hasher: &mut H) {
        let InputPin {
            from: _,
            data_type: _,
        } = self;
    }
}

impl<T> InputPin<T> {
    pub fn new(from: Operand) -> Self {
        Self {
            from,
            data_type: PhantomData,
        }
    }
}

/// An input whose data type is only known when the op is built - an
/// `OpConvert`'s source, a uniform field: an [`InputPin`] without the type
/// parameter, read with `GpuContext::resolve_value`. An op never holds a bare
/// `Operand`, so its derived `Hash` never keys on an address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UntypedInputPin {
    pub from: Operand,
}

/// Hashes nothing, like [`InputPin`].
impl std::hash::Hash for UntypedInputPin {
    fn hash<H: std::hash::Hasher>(&self, _hasher: &mut H) {
        let UntypedInputPin { from: _ } = self;
    }
}

/// What an op reads - every pin's producer, in field order - and what keys
/// it beside them: its configuration. Derived (`#[derive(InputPins)]`)
/// rather than listed by hand, so neither a pin nor a field of its
/// configuration can be left out of the op's key.
pub trait InputPins {
    fn push_inputs(&self, inputs: &mut Vec<Operand>);

    /// Hashes what it computes, not where it sits: every field but its pins,
    /// where it sits and the functions it calls, and of its pins their shape
    /// alone (how many, which are there). What a pin is plugged into keys it
    /// through its producer's key (`graph/keying.rs`), and a callee through
    /// its output keys (`graph/plan.rs`). See `218-Keys and Pull Execution.md`.
    fn hash_configuration<H: Hasher>(&self, hasher: &mut H);

    fn inputs(&self) -> Vec<Operand> {
        let mut inputs = Vec::new();
        self.push_inputs(&mut inputs);
        inputs
    }

    /// The key of its configuration (`hash_configuration`).
    fn configuration_key(&self) -> Key {
        let mut hasher = KeyHasher::new();
        self.hash_configuration(&mut hasher);
        hasher.finish_key()
    }
}

/// A pin configures nothing: it is an address.
impl<T> InputPins for InputPin<T> {
    fn push_inputs(&self, inputs: &mut Vec<Operand>) {
        inputs.push(self.from);
    }

    fn hash_configuration<H: Hasher>(&self, _hasher: &mut H) {}
}

impl InputPins for UntypedInputPin {
    fn push_inputs(&self, inputs: &mut Vec<Operand>) {
        inputs.push(self.from);
    }

    fn hash_configuration<H: Hasher>(&self, _hasher: &mut H) {}
}

impl<Pins: InputPins> InputPins for Option<Pins> {
    fn push_inputs(&self, inputs: &mut Vec<Operand>) {
        if let Some(pins) = self {
            pins.push_inputs(inputs);
        }
    }

    fn hash_configuration<H: Hasher>(&self, hasher: &mut H) {
        self.is_some().hash(hasher);
        if let Some(pins) = self {
            pins.hash_configuration(hasher);
        }
    }
}

impl<Pins: InputPins> InputPins for Vec<Pins> {
    fn push_inputs(&self, inputs: &mut Vec<Operand>) {
        for pins in self {
            pins.push_inputs(inputs);
        }
    }

    fn hash_configuration<H: Hasher>(&self, hasher: &mut H) {
        self.len().hash(hasher);
        for pins in self {
            pins.hash_configuration(hasher);
        }
    }
}

impl<Pins: InputPins> InputPins for Box<Pins> {
    fn push_inputs(&self, inputs: &mut Vec<Operand>) {
        Pins::push_inputs(self, inputs);
    }

    fn hash_configuration<H: Hasher>(&self, hasher: &mut H) {
        Pins::hash_configuration(self, hasher);
    }
}
