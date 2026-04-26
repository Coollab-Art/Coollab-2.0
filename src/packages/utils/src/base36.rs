/// FNV-1a hash of two strings. Stable across Rust versions (unlike `DefaultHasher`).
/// See `66-Project Save-Load.md`.
pub fn stable_hash_two_strings(a: &str, b: &str) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;
    let mut hash = FNV_OFFSET_BASIS;
    for byte in a.bytes().chain([0xFF]).chain(b.bytes()) {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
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
    result.reverse();
    String::from_utf8(result).unwrap() // Safe: DIGITS only contains ASCII characters
}
