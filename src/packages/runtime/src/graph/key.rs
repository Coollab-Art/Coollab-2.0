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
    use crate::operations::input_pin::InputPin;
    use crate::operations::prelude::*;
    use slots::prelude::*;

    #[test]
    fn an_op_hash_is_its_configuration_not_its_pin_addresses() {
        let plugged_into = |op: usize| OpImageSize {
            label: None,
            image: InputPin::new(Operand::Op {
                op: OpIndex(op),
                output: 0,
            }),
        };
        assert_eq!(Key::of(&plugged_into(0)), Key::of(&plugged_into(1)));
        let labelled = OpImageSize {
            label: Some("size".to_owned()),
            ..plugged_into(0)
        };
        assert_ne!(Key::of(&plugged_into(0)), Key::of(&labelled));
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
