use siphasher::sip128::{Hasher128, SipHasher13};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

/// A 128-bit content hash: of an op's configuration and its inputs' keys,
/// of a constant's or a variable's value, of a call argument - computed by
/// `graph/keying.rs`. Deterministic within a build (fixed hasher keys);
/// not for storing - a stored hash comes from `utils::stable_hash*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(u128);

impl Key {
    pub fn of(hashable: &impl Hash) -> Key {
        let mut hasher = KeyHasher::new();
        hashable.hash(&mut hasher);
        hasher.finish_key()
    }

    /// A key no other call returns: for what is made from something no key
    /// can name, a capture of the screen.
    pub fn unique() -> Key {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Key::of(&("unique", NEXT.fetch_add(1, Ordering::Relaxed)))
    }

    /// The key of output `index` of outputs keyed by `self`.
    pub fn of_output(self, index: usize) -> Key {
        Key::of(&(self, index))
    }
}

/// One pull's number, unique for the runtime's lifetime: the clock the
/// cache store dates its entries and asked-for keys with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct PullId(pub u64);

/// The one hasher keys come from: SipHash-1-3 with fixed keys, 128-bit out.
pub struct KeyHasher(SipHasher13);

impl KeyHasher {
    pub fn new() -> Self {
        Self(SipHasher13::new_with_keys(0, 0))
    }

    pub fn finish_key(&self) -> Key {
        Key(self.0.finish128().as_u128())
    }
}

impl Default for KeyHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0.finish()
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0.write(bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::operations::CallRate;
    use crate::operations::input_pin::{InputPin, UntypedInputPin};
    use crate::operations::prelude::*;
    use slots::prelude::*;

    /// What an op computes, not where it sits: not what its pins are plugged
    /// into.
    #[test]
    fn an_op_configuration_is_not_its_pin_addresses() {
        let plugged_into = |op: usize| OpImageSize {
            image: InputPin::new(Operand::Op {
                op: OpIndex(op),
                output: 0,
            }),
        };
        assert_eq!(
            plugged_into(0).configuration_key(),
            plugged_into(1).configuration_key()
        );
    }

    /// Nor the function it calls, whose output keys say what it computed -
    /// a function's id hashes where its ops' pins are plugged. But how many
    /// pins it has is.
    #[test]
    fn an_op_configuration_is_not_its_callee_but_holds_how_many_pins_it_has() {
        let mut functions = ExecutableBuilder::new();
        let mut callee = |parameter: usize| {
            let size = Operation::ImageSize(OpImageSize {
                image: InputPin::new(Operand::Parameter(parameter)),
            });
            functions
                .add(DataFunctionCode {
                    operations: vec![size],
                    ..DataFunctionCode::default()
                })
                .unwrap()
        };
        let (first, second) = (callee(0), callee(1));
        assert_ne!(first, second);
        let call = |function: DataFunctionId, argument_count: usize| OpCall {
            function,
            arguments: (0..argument_count)
                .map(|_| UntypedInputPin {
                    from: Operand::Parameter(0),
                })
                .collect(),
            call_site: None,
            rate: CallRate::EveryFrame,
        };
        assert_eq!(
            call(first, 1).configuration_key(),
            call(second, 1).configuration_key()
        );
        assert_ne!(
            call(first, 1).configuration_key(),
            call(first, 2).configuration_key()
        );
    }

    #[test]
    fn a_value_keys_by_content() {
        assert_eq!(
            Key::of(&Value::Number(NumberValue(1.5))),
            Key::of(&Value::Number(NumberValue(1.5)))
        );
        assert_ne!(
            Key::of(&Value::Number(NumberValue(1.5))),
            Key::of(&Value::Number(NumberValue(2.0)))
        );
    }
}
