/// `"s"` unless `count` is exactly 1, for interpolating straight after a noun:
/// `format!("{count} reference{}", plural_suffix(count))`. Generic so a `u32` count
/// needs no cast at the call site.
pub fn plural_suffix<T: PartialEq + From<u8>>(count: T) -> &'static str {
    if count == T::from(1) { "" } else { "s" }
}

/// True if `s` is snake_case: only lowercase ASCII letters, digits and underscores,
/// and no double underscore. A single leading or trailing underscore is fine.
pub fn is_snake_case(s: &str) -> bool {
    if s.contains("__") {
        return false;
    }
    s.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// Check if `keyword` appears in `text` as a standalone identifier (word-boundary aware),
/// not as part of a larger word - e.g. `contains_keyword("TIMEDELTA", "TIME")` is false.
pub fn contains_keyword(text: &str, keyword: &str) -> bool {
    let keyword = keyword.as_bytes();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i + keyword.len() <= bytes.len() {
        if &bytes[i..i + keyword.len()] == keyword {
            let before_ok = i == 0 || !is_word_char(bytes[i - 1]);
            let after_ok =
                i + keyword.len() == bytes.len() || !is_word_char(bytes[i + keyword.len()]);
            if before_ok && after_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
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
        assert!(is_snake_case("_extras"));
        assert!(is_snake_case("_extras_with_refs"));
        assert!(is_snake_case("trailing_"));
        assert!(is_snake_case("_both_"));
        assert!(is_snake_case(""));
        assert!(is_snake_case("_"));
    }

    #[test]
    fn is_snake_case_rejects_malformed_names() {
        assert!(!is_snake_case("__two_leading"));
        assert!(!is_snake_case("two_trailing__"));
        assert!(!is_snake_case("double__underscore"));
        assert!(!is_snake_case("CamelCase"));
        assert!(!is_snake_case("has space"));
        assert!(!is_snake_case("dash-ed"));
    }

    #[test]
    fn contains_keyword_does_not_confuse_prefixes() {
        assert!(!contains_keyword("TIMEDELTA", "TIME"));
        assert!(contains_keyword("TIMEDELTA", "TIMEDELTA"));
        assert!(contains_keyword("x + TIME * 2.0", "TIME"));
        assert!(!contains_keyword("x + TIME * 2.0", "TIMEDELTA"));
    }

    #[test]
    fn contains_keyword_respects_word_boundaries() {
        assert!(!contains_keyword("MY_FRAMEINDEX", "FRAMEINDEX"));
        assert!(!contains_keyword("FRAMEINDEX_2", "FRAMEINDEX"));
        assert!(contains_keyword("if (FRAMEINDEX == 0)", "FRAMEINDEX"));
        assert!(contains_keyword("FRAMEINDEX", "FRAMEINDEX"));
    }
}

/// `T`'s name without its module path or generics: `HashMap` for
/// `std::collections::HashMap<String, Vec<u8>>`. For grouping by type, as
/// the task statistics do; `std::any::type_name` is not stable across
/// compiler versions, so never store it.
pub fn short_type_name<T: ?Sized>() -> &'static str {
    let name = std::any::type_name::<T>();
    let name = name.split('<').next().unwrap_or(name);
    name.rsplit("::").next().unwrap_or(name)
}

#[cfg(test)]
mod short_type_name_tests {
    use super::short_type_name;

    #[test]
    fn it_drops_the_module_path_and_the_generics() {
        struct Compile;
        assert_eq!(short_type_name::<Compile>(), "Compile");
        // The generic's own path would otherwise be what is left.
        assert_eq!(
            short_type_name::<std::collections::HashMap<String, Vec<u8>>>(),
            "HashMap"
        );
    }
}
