/// FNV-1a hash of a string. Stable across Rust versions (unlike `DefaultHasher`).
/// See `64-Project Save-Load.md`.
pub fn stable_hash(text: &str) -> u64 {
    fnv1a(text.bytes())
}

/// The two strings are separated by a byte no UTF-8 encoding contains, so
/// `("ab", "c")` and `("a", "bc")` hash differently.
pub fn stable_hash_two_strings(a: &str, b: &str) -> u64 {
    fnv1a(a.bytes().chain([0xFF]).chain(b.bytes()))
}

/// [`stable_hash`] of raw bytes: a checksum that reads the same in every
/// version.
pub fn stable_hash_of_bytes(bytes: &[u8]) -> u64 {
    fnv1a(bytes.iter().copied())
}

fn fnv1a(bytes: impl Iterator<Item = u8>) -> u64 {
    let mut hasher = StableHasher::new();
    for byte in bytes {
        hasher.write_byte(byte);
    }
    hasher.finish()
}

/// [`stable_hash_of_bytes`] fed piece by piece: a file hashed chunk by chunk
/// hashes as it would whole, without being held in memory.
#[derive(Clone, Copy, Debug)]
pub struct StableHasher {
    hash: u64,
}

impl Default for StableHasher {
    fn default() -> Self {
        const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
        Self {
            hash: FNV_OFFSET_BASIS,
        }
    }
}

impl StableHasher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.write_byte(*byte);
        }
    }

    fn write_byte(&mut self, byte: u8) {
        const FNV_PRIME: u64 = 0x100000001b3;
        self.hash ^= byte as u64;
        self.hash = self.hash.wrapping_mul(FNV_PRIME);
    }

    pub fn finish(&self) -> u64 {
        self.hash
    }
}

/// Hashes what a writer such as `serde_json::to_writer` streams, as
/// [`stable_hash_of_bytes`] would hash it whole.
impl std::io::Write for StableHasher {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        StableHasher::write(self, bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub fn format_base36(value: u64) -> String {
    if value == 0 {
        return "0".to_owned();
    }
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut result = Vec::new();
    let mut remaining = value;
    while remaining > 0 {
        result.push(DIGITS[(remaining % 36) as usize]);
        remaining /= 36;
    }
    result.into_iter().rev().map(char::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What lets a stored hash be checked against a file read in chunks.
    #[test]
    fn hashing_in_pieces_hashes_as_hashing_whole() {
        let bytes = b"a file read in pieces of any size";
        let mut hasher = StableHasher::new();
        for piece in bytes.chunks(5) {
            hasher.write(piece);
        }
        assert_eq!(hasher.finish(), stable_hash_of_bytes(bytes));
    }

    #[test]
    fn format_base36_zero() {
        assert_eq!(format_base36(0), "0");
    }

    #[test]
    fn format_base36_small_values() {
        assert_eq!(format_base36(1), "1");
        assert_eq!(format_base36(9), "9");
        assert_eq!(format_base36(10), "a");
        assert_eq!(format_base36(35), "z");
        assert_eq!(format_base36(36), "10");
        assert_eq!(format_base36(37), "11");
    }

    #[test]
    fn format_base36_large_value() {
        // 36^2 = 1296
        assert_eq!(format_base36(1296), "100");
        // u64::MAX should not panic
        let _ = format_base36(u64::MAX);
    }

    #[test]
    fn stable_hash_is_deterministic() {
        let a = stable_hash_two_strings("foo", "bar");
        let b = stable_hash_two_strings("foo", "bar");
        assert_eq!(a, b);
    }

    #[test]
    fn stable_hash_distinguishes_swapped_inputs() {
        let a = stable_hash_two_strings("foo", "bar");
        let b = stable_hash_two_strings("bar", "foo");
        assert_ne!(a, b);
    }

    #[test]
    fn stable_hash_distinguishes_boundary_position() {
        // The 0xFF separator must prevent "ab"+"c" colliding with "a"+"bc".
        let a = stable_hash_two_strings("ab", "c");
        let b = stable_hash_two_strings("a", "bc");
        assert_ne!(a, b);
    }

    /// Stability across versions: do NOT change these constants when refactoring.
    /// If this test fails after a refactor, project save-load is broken
    /// (see `64-Project Save-Load.md`). Replacing FNV-1a with a different hash,
    /// changing the separator byte, or switching to `DefaultHasher` would all
    /// produce different outputs here.
    #[test]
    fn stable_hash_known_values() {
        assert_eq!(stable_hash_two_strings("foo", "bar"), 0x546a396717cf7f5d);
        assert_eq!(
            stable_hash_two_strings("isf_name", "variable_NAME"),
            0x4e139eae6d470a80
        );
        assert_eq!(stable_hash_two_strings("", ""), 0xaf64724c8602eb6e);
    }
}
