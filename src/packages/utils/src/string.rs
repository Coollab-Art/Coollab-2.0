/// True if `s` is snake_case: non-empty, only lowercase ASCII letters, digits
/// and underscores, no leading/trailing underscore and no double underscore.
pub fn is_snake_case(s: &str) -> bool {
    if s.is_empty() {
        return false;
    }
    if s.starts_with('_') || s.ends_with('_') {
        return false;
    }
    if s.contains("__") {
        return false;
    }
    s.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_snake_case_accepts_valid_names() {
        assert!(is_snake_case("load_image"));
        assert!(is_snake_case("horizontal_fit_x"));
        assert!(is_snake_case("frame0"));
        assert!(is_snake_case("a"));
    }

    #[test]
    fn is_snake_case_rejects_malformed_names() {
        assert!(!is_snake_case(""));
        assert!(!is_snake_case("_leading"));
        assert!(!is_snake_case("trailing_"));
        assert!(!is_snake_case("double__underscore"));
        assert!(!is_snake_case("CamelCase"));
        assert!(!is_snake_case("has space"));
        assert!(!is_snake_case("dash-ed"));
    }
}
