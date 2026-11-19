use std::hash::{DefaultHasher, Hash, Hasher};

/// A hash that lasts one session: compared within a run, never stored -
/// `DefaultHasher` changes across Rust versions. A hash that is stored comes
/// from [`crate::stable_hash`] instead.
pub fn session_hash(value: &impl Hash) -> u64 {
    session_hash_with(|hasher| value.hash(hasher))
}

/// [`session_hash`] of what `write` feeds the hasher: several values, or a
/// sequence that is no single value.
pub fn session_hash_with(write: impl FnOnce(&mut DefaultHasher)) -> u64 {
    let mut hasher = DefaultHasher::new();
    write(&mut hasher);
    hasher.finish()
}
