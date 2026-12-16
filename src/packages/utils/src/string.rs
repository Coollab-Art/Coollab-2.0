/// `"s"` unless `count` is exactly 1, for interpolating straight after a noun:
/// `format!("{count} reference{}", plural_suffix(count))`. Generic so a `u32` count
/// needs no cast at the call site.
pub fn plural_suffix<T: PartialEq + From<u8>>(count: T) -> &'static str {
    if count == T::from(1) { "" } else { "s" }
}

/// `text` without the byte order mark an editor may save at the start of a UTF-8 file, which no
/// parser expects.
pub fn without_bom(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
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

/// `code` with each character of its `//` and `/* */` comments a space, its
/// line breaks kept: every other character stays at its line and column, and
/// no two words a comment separated are joined.
pub fn blank_comments(code: &str) -> String {
    enum State {
        Code,
        LineComment,
        BlockComment,
    }

    let mut state = State::Code;
    let mut blanked = String::with_capacity(code.len());
    let mut chars = code.chars().peekable();
    while let Some(character) = chars.next() {
        match state {
            // The guards' `next_if_eq` consume the second marker char (`/`, `*`) so it isn't re-examined - e.g. the
            // `*` of `/*` must not later be mistaken for the `*` of a closing `*/`.
            State::Code => match character {
                '/' if chars.next_if_eq(&'/').is_some() => {
                    blanked.push_str("  ");
                    state = State::LineComment;
                }
                '/' if chars.next_if_eq(&'*').is_some() => {
                    blanked.push_str("  ");
                    state = State::BlockComment;
                }
                _ => blanked.push(character),
            },
            State::LineComment => {
                if character == '\n' {
                    blanked.push('\n');
                    state = State::Code;
                } else {
                    blanked.push(' ');
                }
            }
            State::BlockComment => {
                if character == '*' && chars.next_if_eq(&'/').is_some() {
                    blanked.push_str("  ");
                    state = State::Code;
                } else if character == '\n' {
                    blanked.push('\n');
                } else {
                    blanked.push(' ');
                }
            }
        }
    }
    blanked
}

fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// `text`'s [`words`], lowercased and joined by `_`: `inputImage` and
/// `Target Position` give `input_image` and `target_position`, `URLPath`
/// gives `url_path`, `Größe` gives `gr_e`.
pub fn to_snake_case(text: &str) -> String {
    joined(text, "_", |word, joined| {
        joined.extend(word.chars().map(|c| c.to_ascii_lowercase()))
    })
}

/// `text`'s [`words`], each [`capitalized`], joined by spaces, as a user reads
/// a name: `input_image`, `inputImage` and `URLPath` give `Input Image`,
/// `Input Image` and `URL Path`.
pub fn to_title_case(text: &str) -> String {
    joined(text, " ", |word, joined| {
        let mut characters = word.chars();
        if let Some(first) = characters.next() {
            joined.push(first.to_ascii_uppercase());
            joined.push_str(characters.as_str());
        }
    })
}

/// `text`'s [`words`], each written by `write` after `separator`: one
/// allocation, as labels are written for every pin of a frame.
fn joined(text: &str, separator: &str, write: impl Fn(&str, &mut String)) -> String {
    let mut joined = String::with_capacity(text.len() + 4);
    for (index, word) in words(text).into_iter().enumerate() {
        if index > 0 {
            joined.push_str(separator);
        }
        write(word, &mut joined);
    }
    joined
}

/// `text`'s words, their letters as they are. A word starts after a
/// separator, at a lowercase-to-uppercase step, and before the last capital
/// of a run followed by a lowercase letter (`URLPath` is `URL`, `Path`).
/// Anything but an ASCII letter or digit is a separator; a text with no
/// letter or digit has none.
fn words(text: &str) -> Vec<&str> {
    let characters: Vec<(usize, char)> = text.char_indices().collect();
    let mut words = Vec::new();
    let mut start: Option<usize> = None;
    let mut previous: Option<char> = None;
    for (position, &(index, character)) in characters.iter().enumerate() {
        if !character.is_ascii_alphanumeric() {
            if let Some(begin) = start.take() {
                words.push(&text[begin..index]);
            }
        } else {
            let next_is_lowercase =
                (characters.get(position + 1)).is_some_and(|(_, next)| next.is_ascii_lowercase());
            let starts_a_word = character.is_ascii_uppercase()
                && previous.is_some_and(|before| {
                    before.is_ascii_lowercase()
                        || before.is_ascii_digit()
                        || (before.is_ascii_uppercase() && next_is_lowercase)
                });
            match start {
                Some(begin) if starts_a_word => {
                    words.push(&text[begin..index]);
                    start = Some(index);
                }
                Some(_) => {}
                None => start = Some(index),
            }
        }
        previous = Some(character);
    }
    if let Some(begin) = start {
        words.push(&text[begin..]);
    }
    words
}

/// The first of `numbered(1)`, `numbered(2)`... that `is_taken` refuses: a name no other has,
/// "Layer 3" after "Layer 1" and "Layer 2".
pub fn first_unused(numbered: impl Fn(u32) -> String, is_taken: impl Fn(&str) -> bool) -> String {
    let mut number = 1;
    loop {
        let candidate = numbered(number);
        if !is_taken(&candidate) || number == u32::MAX {
            return candidate;
        }
        number += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_unused_number_skips_those_taken() {
        let taken = ["Layer 1", "Layer 2", "Layer 4"];
        let name = first_unused(
            |number| format!("Layer {number}"),
            |name| taken.contains(&name),
        );
        assert_eq!(name, "Layer 3");
    }

    #[test]
    fn to_title_case_capitalises_each_word_and_keeps_acronyms() {
        assert_eq!(to_title_case("input_image"), "Input Image");
        assert_eq!(to_title_case("inputImage"), "Input Image");
        assert_eq!(to_title_case("URLPath"), "URL Path");
        assert_eq!(to_title_case("drive-color"), "Drive Color");
        assert_eq!(to_title_case("Minimum rate"), "Minimum Rate");
        assert_eq!(to_title_case("_"), "");
    }

    #[test]
    fn to_snake_case_splits_words_at_case_changes_and_separators() {
        assert_eq!(to_snake_case("inputImage"), "input_image");
        assert_eq!(to_snake_case("Target Position"), "target_position");
        assert_eq!(to_snake_case("URLPath"), "url_path");
        assert_eq!(to_snake_case("INPUT2"), "input2");
        assert_eq!(to_snake_case("input_Image"), "input_image");
        assert_eq!(to_snake_case("  spaced -- out  "), "spaced_out");
        assert_eq!(to_snake_case("blur2Radius"), "blur2_radius");
        assert_eq!(to_snake_case("Größe"), "gr_e");
        assert_eq!(to_snake_case("--"), "");
    }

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
/// `std::collections::HashMap<String, Vec<u8>>`. `std::any::type_name` is
/// not stable across compiler versions, so never store it.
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

/// `text` with its first letter upper case: "a node" becomes "A node".
pub fn capitalized(text: &str) -> String {
    let mut characters = text.chars();
    match characters.next() {
        Some(first) => first.to_uppercase().chain(characters).collect(),
        None => String::new(),
    }
}
