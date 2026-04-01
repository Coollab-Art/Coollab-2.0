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
