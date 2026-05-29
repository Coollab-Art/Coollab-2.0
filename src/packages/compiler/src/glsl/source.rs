//! Generic byte-level utilities for manipulating GLSL source code. Pure text
//! mechanics: no knowledge of ISF, Shadertoy, or any other dialect. Safe to
//! use on GLSL from any source.

use crate::error::*;

/// Which shader stage external-GLSL fixes are being applied to. Used to gate
/// vertex-only fixups like `gl_VertexID` -> `gl_VertexIndex`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderStage {
    Fragment,
    Vertex,
}

impl ShaderStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Fragment => "fragment",
            Self::Vertex => "vertex",
        }
    }
}

/// Returns `true` if `b` is part of a GLSL identifier (ASCII alphanumeric or `_`).
pub fn is_word_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Advance past ASCII whitespace, returning the next non-whitespace index.
pub fn skip_whitespace(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

/// Check if `keyword` appears as a standalone identifier (not part of a larger word).
pub fn contains_keyword(code: &str, keyword: &str) -> bool {
    let keyword = keyword.as_bytes();
    let bytes = code.as_bytes();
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

/// Check if `keyword` appears as a standalone word at position `i` in `bytes`.
pub fn there_is_keyword_at(bytes: &[u8], i: usize, keyword: &[u8]) -> bool {
    i + keyword.len() <= bytes.len()
        && &bytes[i..i + keyword.len()] == keyword
        && (i == 0 || !is_word_char(bytes[i - 1]))
        && (i + keyword.len() == bytes.len() || !is_word_char(bytes[i + keyword.len()]))
}

/// Replace all standalone occurrences of `keyword` with `replacement` (word-boundary aware).
// TODO(ISF): `bytes[i] as char` corrupts non-ASCII (doubles each byte per pass). Currently safe
// because comments are stripped early, but if we reuse this function outside the ISF pipeline
// we should switch to Vec<u8> as the result buffer to copy raw bytes verbatim.
pub fn replace_keyword(code: &str, keyword: &str, replacement: &str) -> String {
    let keyword = keyword.as_bytes();
    let bytes = code.as_bytes();
    let mut result = String::with_capacity(code.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + keyword.len() <= bytes.len()
            && &bytes[i..i + keyword.len()] == keyword
            && (i == 0 || !is_word_char(bytes[i - 1]))
            && (i + keyword.len() == bytes.len() || !is_word_char(bytes[i + keyword.len()]))
        {
            result.push_str(replacement);
            i += keyword.len();
        } else {
            result.push(bytes[i] as char);
            i += 1;
        }
    }
    result
}

/// Find the position of the closing `)` that matches the opening `(` at `open_paren`.
/// Returns `None` if no matching paren is found (malformed code).
pub fn find_matching_paren(bytes: &[u8], open_paren: usize) -> Option<usize> {
    debug_assert_eq!(bytes[open_paren], b'(');
    let mut depth = 1;
    let mut i = open_paren + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Find the position of the first top-level comma in a byte slice,
/// respecting nested parentheses.
pub fn find_top_level_comma(bytes: &[u8]) -> Option<usize> {
    let mut depth = 0;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// Extract the first argument from a comma-separated argument list, respecting nested parentheses.
/// E.g. `"sampler2D(tex, samp), uv"` -> `"sampler2D(tex, samp)"` (not `"sampler2D(tex"`).
pub fn first_top_level_arg(args: &str) -> &str {
    let bytes = args.as_bytes();
    let mut depth = 0;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => return args[..i].trim(),
            _ => {}
        }
    }
    args.trim()
}

/// Remove all GLSL comments (`// ...` and `/* ... */`) from the source code.
/// This is used to avoid false positives when checking if a keyword is actually used
/// (as opposed to just mentioned in a comment).
pub fn strip_glsl_comments(code: &str) -> String {
    let bytes = code.as_bytes();
    // Use Vec<u8> instead of String to copy non-ASCII bytes verbatim.
    // Using `String::push(bytes[i] as char)` would reinterpret each byte as a Unicode
    // code point, re-encoding it as a longer UTF-8 sequence (e.g. 0xE2 -> U+00E2 -> 2 bytes).
    // This matters because check_for_non_ascii() runs after this and needs the original bytes
    // to display the correct character in its error message.
    let mut result = Vec::with_capacity(code.len());
    let mut i = 0;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            // Line comment: skip until end of line
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
        } else if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            // Block comment: skip until */
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i += 2; // Skip the closing */
        } else {
            result.push(bytes[i]);
            i += 1;
        }
    }
    // SAFETY: input is valid UTF-8, we only remove complete comment spans (delimited by ASCII
    // tokens), and copy all other bytes verbatim, so the result is still valid UTF-8.
    String::from_utf8(result)
        .expect("stripping comments from valid UTF-8 should produce valid UTF-8")
}

/// GLSL only allows ASCII characters. Non-ASCII (e.g. smart quotes, accented letters)
/// would cause confusing errors from naga, so we detect them early with a clear message.
/// Should be called on comment-stripped code, since comments can legitimately contain non-ASCII.
pub fn check_for_non_ascii(code: &str, stage: ShaderStage) -> Result<()> {
    for line in code.lines() {
        let Some(col) = line.bytes().position(|b| !b.is_ascii()) else {
            continue;
        };
        // `col` is the FIRST non-ASCII byte. In valid UTF-8 (guaranteed by &str),
        // a continuation byte is only ever preceded by a lead byte that is itself non-ASCII,
        // so this position is always a UTF-8 char boundary and `chars().next()` is always Some.
        let Some(char) = line[col..].chars().next() else {
            debug_assert!(false, "non-ASCII byte at non-char-boundary in valid UTF-8");
            continue;
        };
        return Err(format!(
            "Non-ASCII character '{char}' (U+{:04X}) in {kind} shader. GLSL only supports ASCII.",
            char as u32,
            kind = stage.label(),
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_glsl_comments_removes_line_comments() {
        assert_eq!(
            strip_glsl_comments("float x = 1.0; // this is TIME\nfloat y = 2.0;"),
            "float x = 1.0; \nfloat y = 2.0;"
        );
    }

    #[test]
    fn strip_glsl_comments_removes_block_comments() {
        assert_eq!(
            strip_glsl_comments("float x = /* TIME */ 1.0;"),
            "float x =  1.0;"
        );
    }

    #[test]
    fn strip_glsl_comments_removes_multiline_block_comments() {
        assert_eq!(
            strip_glsl_comments("a\n/* block\ncomment\nwith TIME */\nb"),
            "a\n\nb"
        );
    }

    #[test]
    fn strip_glsl_comments_ignores_slash_inside_block_comment() {
        assert_eq!(
            strip_glsl_comments("/* // not a line comment */ real_code"),
            " real_code"
        );
    }

    #[test]
    fn strip_glsl_comments_ignores_block_start_inside_line_comment() {
        assert_eq!(
            strip_glsl_comments("code // /* not a block\nmore_code"),
            "code \nmore_code"
        );
    }

    #[test]
    fn strip_glsl_comments_no_comments() {
        assert_eq!(
            strip_glsl_comments("float x = TIME + 1.0;"),
            "float x = TIME + 1.0;"
        );
    }

    #[test]
    fn contains_keyword_does_not_confuse_time_and_timedelta() {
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

    #[test]
    fn builtin_detection_ignores_keywords_in_comments() {
        let code = r"
            // Uses TIME to animate
            /* Also uses DATE for something */
            float x = myVariable;
        ";
        let stripped = strip_glsl_comments(code);
        assert!(!contains_keyword(&stripped, "TIME"));
        assert!(!contains_keyword(&stripped, "DATE"));
    }

    #[test]
    fn builtin_detection_finds_keywords_outside_comments() {
        let code = r"
            // This comment mentions TIMEDELTA
            float x = TIME + FRAMEINDEX;
        ";
        let stripped = strip_glsl_comments(code);
        assert!(contains_keyword(&stripped, "TIME"));
        assert!(contains_keyword(&stripped, "FRAMEINDEX"));
        assert!(!contains_keyword(&stripped, "TIMEDELTA"));
        assert!(!contains_keyword(&stripped, "DATE"));
    }

    #[test]
    fn replace_keyword_replaces_standalone_only() {
        assert_eq!(replace_keyword("foo bar foo", "foo", "X"), "X bar X");
    }

    #[test]
    fn replace_keyword_respects_word_boundaries() {
        // `foobar` should NOT be touched.
        assert_eq!(replace_keyword("foobar foo", "foo", "X"), "foobar X");
        assert_eq!(replace_keyword("foo barfoo", "foo", "X"), "X barfoo");
    }

    #[test]
    fn replace_keyword_at_start_and_end_of_string() {
        assert_eq!(replace_keyword("foo", "foo", "X"), "X");
        assert_eq!(replace_keyword("foo middle foo", "foo", "X"), "X middle X");
    }

    #[test]
    fn replace_keyword_empty_input_returns_empty() {
        assert_eq!(replace_keyword("", "foo", "X"), "");
    }

    #[test]
    fn is_word_char_handles_ascii_correctly() {
        assert!(is_word_char(b'a'));
        assert!(is_word_char(b'Z'));
        assert!(is_word_char(b'0'));
        assert!(is_word_char(b'_'));
        assert!(!is_word_char(b' '));
        assert!(!is_word_char(b'('));
        assert!(!is_word_char(b'.'));
    }

    #[test]
    fn find_matching_paren_simple() {
        let code = "f(x)";
        let open = code.find('(').unwrap();
        assert_eq!(find_matching_paren(code.as_bytes(), open), Some(3));
    }

    #[test]
    fn find_matching_paren_nested() {
        let code = "f(g(x), y)";
        let open = code.find('(').unwrap();
        assert_eq!(find_matching_paren(code.as_bytes(), open), Some(9));
    }

    #[test]
    fn find_matching_paren_unterminated_returns_none() {
        let code = "f(x";
        let open = code.find('(').unwrap();
        assert_eq!(find_matching_paren(code.as_bytes(), open), None);
    }

    #[test]
    fn first_top_level_arg_returns_only_arg() {
        assert_eq!(first_top_level_arg("uv"), "uv");
    }

    #[test]
    fn first_top_level_arg_splits_on_top_level_comma() {
        assert_eq!(first_top_level_arg("a, b"), "a");
    }

    #[test]
    fn first_top_level_arg_respects_nested_parens() {
        // The inner comma is inside parens; the split should be on the outer one.
        assert_eq!(
            first_top_level_arg("sampler2D(tex, samp), uv"),
            "sampler2D(tex, samp)"
        );
    }

    #[test]
    fn first_top_level_arg_trims_whitespace() {
        assert_eq!(first_top_level_arg("  a  , b"), "a");
    }

    #[test]
    fn find_top_level_comma_returns_top_level_position() {
        let bytes = b"a(b, c), d";
        let pos = find_top_level_comma(bytes);
        assert_eq!(pos, Some(7));
    }

    #[test]
    fn find_top_level_comma_none_when_no_top_level_comma() {
        assert_eq!(find_top_level_comma(b"a(b, c)"), None);
        assert_eq!(find_top_level_comma(b"abc"), None);
    }
}
