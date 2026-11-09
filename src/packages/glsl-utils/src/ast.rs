//! Thin wrapper over `glsl-lang` for AST-based GLSL manipulation. `glsl-lang` runs its
//! preprocessor (`glsl-lang-pp`) *before* parsing, so `parse` returns a fully-resolved
//! AST: `#ifdef`/`#define`/comments gone, macros expanded. See `79-GLSL AST.md`.

use utils::{Error, Result};

pub use glsl_lang::ast;
pub use glsl_lang::ast::TranslationUnit;
pub use glsl_lang::visitor::{Host, HostMut, Visit, Visitor, VisitorMut};

use glsl_lang::parse::{DefaultParse as _, ParseOptions};

use crate::GLSL_VERSION;
use utils::user_error;

/// `default_version` must equal the `__VERSION__` define we hand naga, so `#if __VERSION__`
/// resolves identically in glsl-lang and naga. ISF shaders omit `#version`, so it always
/// applies. See `79-GLSL AST.md`.
fn parse_options() -> ParseOptions {
    ParseOptions {
        default_version: GLSL_VERSION,
        ..Default::default()
    }
}

pub fn parse(code: &str) -> Result<ast::TranslationUnit> {
    ast::TranslationUnit::parse_with_options(code, &parse_options())
        .map(|(translation_unit, _ctx, _lexer)| translation_unit)
        .map_err(|error| {
            // A non-ASCII char in code (a common copy-paste mistake) makes glsl-lang fail
            // with a terse "invalid token"; surface a clearer message in that case.
            verify_ascii_outside_comments(code)
                .err()
                .unwrap_or_else(|| Error::from(error).context("the GLSL does not parse"))
        })
}

/// Output is not byte-identical to the original source - the transpiler imposes
/// its own formatting, and preprocessor directives and comments are already gone.
pub fn emit(translation_unit: &ast::TranslationUnit) -> String {
    use glsl_lang::transpiler::glsl::{FormattingState, show_translation_unit};
    let mut result = String::new();
    // show_translation_unit only errors if the underlying writer errors; a String
    // writer never does.
    let _ = show_translation_unit(&mut result, translation_unit, FormattingState::default());
    result
}

/// `Err` with a clear message if `code` has a non-ASCII character outside a comment
/// (GLSL allows ASCII only outside comments); `Ok` otherwise.
fn verify_ascii_outside_comments(code: &str) -> Result<()> {
    let Some((character, line, column)) = first_non_ascii_outside_comments(code) else {
        return Ok(());
    };
    Err(user_error!(
        "non-ASCII character '{character}' (U+{:04X}) at line {line}, column {column}",
        character as u32
    )
    .fix("GLSL only allows ASCII: remove the character, or replace it"))
}

/// First non-ASCII char outside `//` and `/* */` comments, with its 1-based (line, column).
fn first_non_ascii_outside_comments(code: &str) -> Option<(char, usize, usize)> {
    enum State {
        Code,
        LineComment,
        BlockComment,
    }

    fn advance(character: char, line: &mut usize, column: &mut usize) {
        if character == '\n' {
            *line += 1;
            *column = 1;
        } else {
            *column += 1;
        }
    }

    let mut state = State::Code;
    let mut line = 1;
    let mut column = 1;
    let mut chars = code.chars().peekable();
    while let Some(character) = chars.next() {
        // (line, column) currently points at `character`; capture before advancing.
        let position = (character, line, column);
        advance(character, &mut line, &mut column);
        match state {
            // The guards' `next_if_eq` consume the second marker char (`/`, `*`) so it isn't re-examined - e.g. the
            // `*` of `/*` must not later be mistaken for the `*` of a closing `*/`.
            State::Code => match character {
                '/' if chars.next_if_eq(&'/').is_some() => {
                    advance('/', &mut line, &mut column);
                    state = State::LineComment;
                }
                '/' if chars.next_if_eq(&'*').is_some() => {
                    advance('*', &mut line, &mut column);
                    state = State::BlockComment;
                }
                _ if !character.is_ascii() => return Some(position),
                _ => {}
            },
            State::LineComment => {
                if character == '\n' {
                    state = State::Code;
                }
            }
            State::BlockComment => {
                if character == '*' && chars.next_if_eq(&'/').is_some() {
                    advance('/', &mut line, &mut column);
                    state = State::Code;
                }
            }
        }
    }
    None
}

pub fn function_call(name: &str, args: Vec<ast::Expr>) -> ast::Expr {
    ast::ExprData::FunCall(ast::FunIdentifierData::ident(name).into(), args).into()
}

pub fn variable(name: &str) -> ast::Expr {
    ast::ExprData::variable(name).into()
}

/// Renames in every identifier position - variable references, function-call
/// names, declarations.
pub fn rename_identifiers(translation_unit: &mut ast::TranslationUnit, renames: &[(&str, &str)]) {
    struct Rename<'a> {
        renames: &'a [(&'a str, &'a str)],
    }
    impl VisitorMut for Rename<'_> {
        fn visit_identifier(&mut self, identifier: &mut ast::Identifier) -> Visit {
            if let Some((_, to)) = self
                .renames
                .iter()
                .find(|(from, _)| identifier.content.0.as_str() == *from)
            {
                identifier.content.0 = (*to).into();
            }
            Visit::Children
        }
    }
    translation_unit.visit_mut(&mut Rename { renames });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parse and re-emit, mirroring how the pipeline resolves `#ifdef`/`#define`
    /// and strips comments up front (parse preprocesses, emit drops directives).
    fn round_trip(code: &str) -> String {
        emit(&parse(code).unwrap())
    }

    #[test]
    fn round_trips_a_simple_shader() {
        let emitted = round_trip("void main() { gl_FragColor = vec4(1.0); }");
        assert!(parse(&emitted).is_ok());
        assert!(emitted.contains("gl_FragColor"));
        assert!(emitted.contains("vec4"));
    }

    #[test]
    fn resolves_top_level_preprocessor_directives() {
        let emitted = round_trip("#define PI 3.14\nfloat area(float r) { return PI * r * r; }");
        // The directive is gone and the macro is expanded.
        assert!(!emitted.contains("#define"));
        assert!(emitted.contains("3.14"));
    }

    #[test]
    fn handles_directive_in_statement_position() {
        // The directive-preserving `glsl` crate rejected this; preprocessing resolves it.
        let emitted = round_trip("void main() {\n#define X 1\n float y = float(X);\n}");
        assert!(!emitted.contains("#define"));
        assert!(parse(&emitted).is_ok());
    }

    #[test]
    fn strips_comments() {
        let emitted = round_trip("float x = 1.0; // comment\nvoid main() {}");
        assert!(!emitted.contains("comment"));
    }

    #[test]
    fn verify_ascii_outside_comments_flags_non_ascii_and_names_it() {
        let err = verify_ascii_outside_comments("float x = \u{201c}1.0\u{201d};")
            .unwrap_err()
            .to_string();
        assert!(err.contains('\u{201c}'), "{err}");
    }

    #[test]
    fn verify_ascii_outside_comments_passes_clean_ascii() {
        assert!(verify_ascii_outside_comments("float x = 1.0;").is_ok());
    }

    #[test]
    fn verify_ascii_outside_comments_ignores_comments() {
        // Non-ASCII confined to comments is legal GLSL, so it must NOT be flagged -
        // even when parsing failed for some unrelated reason.
        assert!(verify_ascii_outside_comments("// caf\u{00e9}\nfloat x = 1.0;").is_ok());
        assert!(verify_ascii_outside_comments("/* caf\u{00e9} */ float x = 1.0;").is_ok());
    }

    #[test]
    fn verify_ascii_outside_comments_reports_line_and_column() {
        // The char is on line 2, after "float " (6 chars), so column 7.
        let err = verify_ascii_outside_comments("float x = 1.0;\nfloat \u{00f1} = 2.0;")
            .unwrap_err()
            .to_string();
        assert!(err.contains("line 2"), "{err}");
        assert!(err.contains("column 7"), "{err}");
    }

    #[test]
    fn verify_ascii_outside_comments_blames_code_not_the_comment() {
        // A non-ASCII comment alongside a non-ASCII char in code must report the one in
        // code (the actual problem), not the earlier one in the comment.
        let err = verify_ascii_outside_comments("// caf\u{00e9}\nfloat \u{00f1} = 1.0;")
            .unwrap_err()
            .to_string();
        assert!(err.contains('\u{00f1}'), "{err}");
        assert!(!err.contains('\u{00e9}'), "{err}");
    }
}
