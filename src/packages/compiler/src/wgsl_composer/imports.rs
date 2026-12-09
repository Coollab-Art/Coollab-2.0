//! The imports at the top of a WGSL file, in WESL's syntax: `import user::shapes::circle;`,
//! `import user::shapes::{circle, ring as annulus};`, nested braces included. Each names its
//! package in full: there is no `package::` or `super::`. naga parses no import, so the reader
//! removes them, each character but the line breaks replaced by a space: naga's line and column
//! numbers stay the file's. See `310-Module Imports.md`.

use super::modules::module_only_import;
use naga::keywords::wgsl::RESERVED_SET;
use std::fmt;
use std::ops::Range;
use utils::{Error, Result, user_error};

/// The path of a module: its package, then its folders and its file, `user::shapes`. Serialized as
/// an import spells it, and checked when deserialized.
#[derive(
    Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, serde::Serialize, serde::Deserialize,
)]
#[serde(try_from = "String", into = "String")]
pub struct ModulePath(Vec<String>);

impl std::str::FromStr for ModulePath {
    type Err = Error;

    /// As an import spells it: `user::shapes`.
    fn from_str(path: &str) -> Result<Self> {
        Self::new(path.split("::").map(str::to_owned).collect())
    }
}

impl TryFrom<String> for ModulePath {
    type Error = Error;

    fn try_from(path: String) -> Result<Self> {
        path.parse()
    }
}

impl From<ModulePath> for String {
    fn from(path: ModulePath) -> String {
        path.to_string()
    }
}

impl ModulePath {
    /// The module of `segments`, its package then its folders and its file: at least two, each
    /// snake_case, as an import names them. Errs naming the segment that is not.
    pub fn new(segments: Vec<String>) -> Result<Self> {
        if segments.len() < 2 {
            return Err(user_error!(
                "`{}` names a package, not a module of it",
                segments.join("::")
            )
            .fix("put the module in a package's folder: `package/module`"));
        }
        if let Some(segment) = (segments.iter()).find(|segment| !is_module_segment(segment)) {
            return Err(
                user_error!("`{segment}` cannot name a package, a folder or a module")
                    .fix("name it in snake_case, starting with a letter: `my_shapes`"),
            );
        }
        Ok(Self(segments))
    }

    pub fn segments(&self) -> &[String] {
        &self.0
    }

    /// Its package: its first segment.
    pub fn package(&self) -> &str {
        self.0.first().map_or("", String::as_str)
    }

    /// The module `self::name`, when `name` was imported from `self` but names a module.
    pub(super) fn joined(&self, name: &str) -> Self {
        let mut segments = self.0.clone();
        segments.push(name.to_owned());
        Self(segments)
    }
}

impl fmt::Display for ModulePath {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0.join("::"))
    }
}

/// Whether `segment` may be a segment of a module's path: snake_case, starting with a letter.
fn is_module_segment(segment: &str) -> bool {
    segment.starts_with(|character: char| character.is_ascii_lowercase())
        && utils::is_snake_case(segment)
}

/// The modules the imports at the top of `wgsl` name, each once, in order.
pub fn imported_modules(wgsl: &str) -> Result<Vec<ModulePath>> {
    let (_, imports) = read_imports(wgsl)?;
    let mut modules: Vec<ModulePath> = Vec::new();
    for import in imports {
        if !modules.contains(&import.module) {
            modules.push(import.module);
        }
    }
    Ok(modules)
}

/// One item imported: `import user::shapes::ring as annulus;` imports `ring` of `user::shapes`
/// under the name `annulus`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) struct Import {
    pub module: ModulePath,
    pub item: String,
    /// What the file calls it: its `as` name, else the item's own.
    pub name: String,
    /// The file's 1-based line of the item's name.
    pub line: usize,
}

impl Import {
    /// Whether `other` imports the same item under the same name, wherever it is written.
    pub fn is_same_import_as(&self, other: &Import) -> bool {
        self.module == other.module && self.item == other.item && self.name == other.name
    }
}

/// `wgsl` without its imports, which are returned: every character of them but the line breaks
/// replaced by a space. An `import` anywhere else in the file is refused, as is a malformed one,
/// each on its line.
pub(super) fn read_imports(wgsl: &str) -> Result<(String, Vec<Import>)> {
    let mut tokens = Tokens::new(wgsl);
    let mut imports = Vec::new();
    let mut spans = Vec::new();
    while let Some(token) = tokens.peek() {
        if token.kind != TokenKind::Identifier("import") {
            break;
        }
        let start = token.span.start;
        tokens.next();
        let end = read_statement(&mut tokens, token.line, &mut imports)?;
        spans.push(start..end);
    }
    // `import` is a reserved word, so nothing else in WGSL is spelled so.
    if let Some(misplaced) = tokens.find(|token| token.kind == TokenKind::Identifier("import")) {
        return Err(
            user_error!("line {}: an import below a declaration", misplaced.line)
                .fix("move it to the top of the file, above every declaration"),
        );
    }
    let blanked = (wgsl.char_indices())
        .map(|(index, character)| {
            let in_an_import = spans.iter().any(|span| span.contains(&index));
            if in_an_import && !matches!(character, '\n' | '\r') {
                ' '
            } else {
                character
            }
        })
        .collect();
    Ok((blanked, imports))
}

const IMPORT_SYNTAX: &str =
    "write it `import package::module::item;`, or `import package::module::{item, other as name};`";

/// Reads one import statement after its `import` keyword, pushing its items onto `imports`, and
/// returns the end of its `;`.
fn read_statement(
    tokens: &mut Tokens,
    statement_line: usize,
    imports: &mut Vec<Import>,
) -> Result<usize> {
    let first = tokens.peek();
    if let Some(Token {
        kind: TokenKind::Identifier(relative @ ("package" | "super")),
        line,
        ..
    }) = first
    {
        return Err(
            user_error!("line {line}: an import relative to `{relative}`")
                .fix("name its package in full: `import user::shapes::circle;`"),
        );
    }
    read_tree(tokens, &[], statement_line, imports)?;
    match tokens.next() {
        Some(Token {
            kind: TokenKind::Punctuation(';'),
            span,
            ..
        }) => Ok(span.end),
        token => Err(unexpected(token, "`;`", statement_line)),
    }
}

/// Reads a path ending in an item or in braces, after `prefix`.
fn read_tree(
    tokens: &mut Tokens,
    prefix: &[String],
    statement_line: usize,
    imports: &mut Vec<Import>,
) -> Result<()> {
    if tokens.peek().map(|token| token.kind) == Some(TokenKind::Punctuation('{')) {
        return read_braces(tokens, prefix, statement_line, imports);
    }
    let (segment, line) = read_identifier(tokens, statement_line)?;
    let mut path = prefix.to_vec();
    path.push(segment);
    match tokens.peek().map(|token| token.kind) {
        Some(TokenKind::PathSeparator) => {
            tokens.next();
            read_tree(tokens, &path, statement_line, imports)
        }
        Some(TokenKind::Identifier("as")) => {
            tokens.next();
            let (name, name_line) = read_identifier(tokens, statement_line)?;
            imports.push(import_of(path, Some(name), name_line)?);
            Ok(())
        }
        _ => {
            imports.push(import_of(path, None, line)?);
            Ok(())
        }
    }
}

fn read_braces(
    tokens: &mut Tokens,
    prefix: &[String],
    statement_line: usize,
    imports: &mut Vec<Import>,
) -> Result<()> {
    let opening = tokens.next();
    let opening_line = opening.map_or(statement_line, |token| token.line);
    if tokens.peek().map(|token| token.kind) == Some(TokenKind::Punctuation('}')) {
        return Err(
            user_error!("line {opening_line}: an import of nothing, `{{}}`")
                .fix("name at least one item between the braces"),
        );
    }
    loop {
        read_tree(tokens, prefix, statement_line, imports)?;
        match tokens.next() {
            Some(Token {
                kind: TokenKind::Punctuation(','),
                ..
            }) => {
                if tokens.peek().map(|token| token.kind) == Some(TokenKind::Punctuation('}')) {
                    tokens.next();
                    return Ok(());
                }
            }
            Some(Token {
                kind: TokenKind::Punctuation('}'),
                ..
            }) => return Ok(()),
            token => return Err(unexpected(token, "`,` or `}`", statement_line)),
        }
    }
}

/// An item of the module `path` without its last segment, the item, named `name` in the file.
fn import_of(mut path: Vec<String>, name: Option<String>, line: usize) -> Result<Import> {
    // A package holds modules, so a module's path is at least `package::module`.
    if path.len() < 3 {
        return Err(module_only_import(&path.join("::"), line));
    }
    let item = path.pop().unwrap_or_default();
    let name = name.unwrap_or_else(|| item.clone());
    if RESERVED_SET.contains(&name) || name.starts_with("__") {
        return Err(
            user_error!("line {line}: `{name}` is a reserved word of WGSL").fix(format!(
                "import it under another name: `{item} as other_name`"
            )),
        );
    }
    Ok(Import {
        module: ModulePath(path),
        item,
        name,
        line,
    })
}

fn read_identifier(tokens: &mut Tokens, statement_line: usize) -> Result<(String, usize)> {
    match tokens.next() {
        Some(Token {
            kind: TokenKind::Identifier(identifier),
            line,
            ..
        }) if identifier != "as" => Ok((identifier.to_owned(), line)),
        token => Err(unexpected(token, "a name", statement_line)),
    }
}

fn unexpected(token: Option<Token>, expected: &str, statement_line: usize) -> Error {
    match token {
        Some(token) => user_error!(
            "line {}: a malformed import, {expected} expected where `{}` is",
            token.line,
            token.text
        ),
        None => {
            user_error!("line {statement_line}: an import the file ends in, never ended by `;`")
        }
    }
    .fix(IMPORT_SYNTAX)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum TokenKind<'a> {
    Identifier(&'a str),
    /// `::`
    PathSeparator,
    Punctuation(char),
}

#[derive(Clone, Debug)]
struct Token<'a> {
    kind: TokenKind<'a>,
    text: &'a str,
    span: Range<usize>,
    /// 1-based.
    line: usize,
}

/// WGSL's tokens as far as imports need them, comments and whitespace skipped.
struct Tokens<'a> {
    text: &'a str,
    position: usize,
    line: usize,
    peeked: Option<Option<Token<'a>>>,
}

impl<'a> Tokens<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            text,
            position: 0,
            line: 1,
            peeked: None,
        }
    }

    fn peek(&mut self) -> Option<Token<'a>> {
        if self.peeked.is_none() {
            self.peeked = Some(self.read());
        }
        self.peeked.clone().flatten()
    }

    fn read(&mut self) -> Option<Token<'a>> {
        self.skip_whitespace_and_comments();
        let rest = &self.text[self.position..];
        let first = rest.chars().next()?;
        let length = if first == '_' || first.is_alphabetic() {
            rest.find(|character: char| character != '_' && !character.is_alphanumeric())
                .unwrap_or(rest.len())
        } else if rest.starts_with("::") {
            2
        } else {
            first.len_utf8()
        };
        let span = self.position..self.position + length;
        let text = &self.text[span.clone()];
        self.position = span.end;
        let kind = if first == '_' || first.is_alphabetic() {
            TokenKind::Identifier(text)
        } else if text == "::" {
            TokenKind::PathSeparator
        } else {
            TokenKind::Punctuation(first)
        };
        Some(Token {
            kind,
            text,
            span,
            line: self.line,
        })
    }

    /// Block comments nest, as WGSL's do.
    fn skip_whitespace_and_comments(&mut self) {
        loop {
            let rest = &self.text[self.position..];
            if let Some(character) = rest.chars().next()
                && character.is_whitespace()
            {
                self.advance(character.len_utf8());
            } else if rest.starts_with("//") {
                self.advance(rest.find('\n').unwrap_or(rest.len()));
            } else if rest.starts_with("/*") {
                let mut depth = 0_usize;
                let mut length = 0;
                while length < rest.len() {
                    let remaining = &rest[length..];
                    if remaining.starts_with("/*") {
                        depth += 1;
                        length += 2;
                    } else if remaining.starts_with("*/") {
                        depth -= 1;
                        length += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        length += remaining.chars().next().map_or(1, char::len_utf8);
                    }
                }
                self.advance(length);
            } else {
                return;
            }
        }
    }

    fn advance(&mut self, length: usize) {
        let end = (self.position + length).min(self.text.len());
        self.line += self.text[self.position..end].matches('\n').count();
        self.position = end;
    }
}

impl<'a> Iterator for Tokens<'a> {
    type Item = Token<'a>;

    fn next(&mut self) -> Option<Token<'a>> {
        match self.peeked.take() {
            Some(peeked) => peeked,
            None => self.read(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn imported(wgsl: &str) -> Vec<(String, String, String)> {
        let (_, imports) = read_imports(wgsl).unwrap();
        (imports.into_iter())
            .map(|import| (import.module.to_string(), import.item, import.name))
            .collect()
    }

    fn owned(triples: &[(&str, &str, &str)]) -> Vec<(String, String, String)> {
        (triples.iter())
            .map(|(module, item, name)| {
                ((*module).to_owned(), (*item).to_owned(), (*name).to_owned())
            })
            .collect()
    }

    /// A stored path is read back as it was written, and one an import could not spell is refused.
    #[test]
    fn a_module_path_deserializes_checked() {
        let path: ModulePath = "user::noise::value".parse().unwrap();
        let serialized = serde_json::to_string(&path).unwrap();
        assert_eq!(
            serde_json::from_str::<ModulePath>(&serialized).unwrap(),
            path
        );
        for refused in [r#""user""#, r#""User::shapes""#, r#""user::""#] {
            assert!(serde_json::from_str::<ModulePath>(refused).is_err());
        }
    }

    #[test]
    fn a_braced_list_with_as_imports_each_item_under_its_name() {
        assert_eq!(
            imported("import user::shapes::{circle, ring as annulus,};\nfn f() {}"),
            owned(&[
                ("user::shapes", "circle", "circle"),
                ("user::shapes", "ring", "annulus"),
            ])
        );
    }

    #[test]
    fn nested_braces_extend_the_path() {
        assert_eq!(
            imported("import user::{shapes::circle, noise::{simplex::value as noise}};"),
            owned(&[
                ("user::shapes", "circle", "circle"),
                ("user::noise::simplex", "value", "noise"),
            ])
        );
    }

    #[test]
    fn an_import_inside_a_comment_is_ignored() {
        let wgsl = "// import user::shapes::circle;\n/* import user::a::b; /* nested */ import user::c::d; */\nimport user::shapes::ring;\nfn f() {}\n// import user::shapes::disk;";
        assert_eq!(imported(wgsl), owned(&[("user::shapes", "ring", "ring")]));
    }

    #[test]
    fn the_rest_of_the_file_keeps_its_lines_and_columns() {
        let wgsl = "import user::shapes::{\n    circle,\n    ring,\n};\n// kept\nfn f() -> f32 { return 1.; }\n";
        let (body, imports) = read_imports(wgsl).unwrap();
        assert_eq!(body.len(), wgsl.len());
        assert_eq!(body.lines().count(), wgsl.lines().count());
        assert_eq!(body.lines().nth(5), wgsl.lines().nth(5));
        assert!(
            body.lines().take(4).all(|line| line.trim().is_empty()),
            "{body}"
        );
        assert_eq!(imports[1].line, 3);
    }

    /// What naga reports on the code below the imports names the file's line.
    #[test]
    fn the_body_s_naga_line_numbers_are_the_file_s() {
        let wgsl = "import user::shapes::{\n    circle,\n};\nfn f() -> f32 { return oops; }\n";
        let (body, _) = read_imports(wgsl).unwrap();
        let error = naga::front::wgsl::parse_str(&body).unwrap_err();
        let (line, _) = error
            .location(&body)
            .map(|location| (location.line_number, location.line_position))
            .unwrap();
        assert_eq!(line, 4);
    }

    #[test]
    fn a_malformed_import_is_refused_on_its_line() {
        for (wgsl, line) in [
            ("fn f() {}", None),
            ("import user::shapes::circle\nfn f() {}", Some(2)),
            ("\nimport user::shapes::{circle ring};", Some(2)),
            ("import user::shapes::{};", Some(1)),
            ("\n\nimport user::shapes::;", Some(3)),
            ("import user::shapes::circle as;", Some(1)),
            ("import user::shapes::circle", Some(1)),
        ] {
            let result = read_imports(wgsl);
            match line {
                None => assert!(result.is_ok(), "{wgsl}"),
                Some(line) => {
                    let error = result.unwrap_err();
                    assert!(
                        error.to_string().contains(&format!("line {line}:")),
                        "{wgsl}: {error}"
                    );
                    assert!(!error.fixes().is_empty());
                }
            }
        }
    }

    #[test]
    fn a_module_only_import_is_refused_with_a_fix() {
        for wgsl in [
            "import user::shapes;",
            "import user::{shapes, noise::value};",
            "import user;",
        ] {
            let error = read_imports(wgsl).unwrap_err();
            assert!(!error.fixes().is_empty(), "{wgsl}");
        }
    }

    #[test]
    fn a_relative_import_is_refused() {
        assert!(read_imports("import package::shapes::circle;").is_err());
        assert!(read_imports("import super::shapes::circle;").is_err());
    }

    #[test]
    fn an_import_below_a_declaration_is_refused_on_its_line() {
        let error = read_imports("import user::a::b;\nfn f() {}\nimport user::a::c;").unwrap_err();
        assert!(error.to_string().contains("line 3:"), "{error}");
    }

    #[test]
    fn an_item_imported_under_a_reserved_word_is_refused() {
        assert!(read_imports("import user::a::b as loop;").is_err());
        assert!(read_imports("import user::a::b as __b;").is_err());
    }
}
