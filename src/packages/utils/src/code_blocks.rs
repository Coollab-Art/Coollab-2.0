//! Files made only of markdown-style fenced code blocks, such as one ```json5 block and one
//! ```wgsl block. Nothing but blank lines may stand outside a block, and the parser knows no
//! language: each kind of file names the blocks it takes, with [`parse_code_file`]. Every such
//! file may hold a ```md block documenting it ([`DOC_BLOCK_LANGUAGE`]).
//!
//! Fences follow CommonMark's: backticks or tildes, indented by 3 spaces at most, and a block
//! opened by N of them closes only on a line of at least N of the same alone, so a block opened by
//! four backticks holds code examples fenced by three.

use crate::{Error, Result, internal_error, user_error, without_bom};

/// The language of the optional block documenting a file: markdown, shown to the user as it is.
pub const DOC_BLOCK_LANGUAGE: &str = "md";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeBlock<'text> {
    /// The first word of the opening fence's info string, compared case-sensitively: `wgsl` for
    /// ```wgsl.
    pub language: &'text str,
    /// The block's code, without the fences and with its trailing whitespace trimmed. Line endings
    /// are kept as in the file (`\r\n` in a CRLF file).
    pub code: &'text str,
    /// The file's 1-based line of the block's first code line, the one after its opening fence.
    pub first_code_line: usize,
}

impl CodeBlock<'_> {
    /// The code preceded by one empty line per line of the file above it: a diagnostic of what
    /// parses it (naga, json5) then names the file's lines, in its message and its rendered
    /// excerpt alike.
    pub fn code_on_its_file_lines(&self) -> String {
        format!("{}{}", "\n".repeat(self.opening_fence_line()), self.code)
    }

    fn opening_fence_line(&self) -> usize {
        self.first_code_line - 1
    }
}

/// A file of code blocks as Coollab reads every one: one block of each language its kind takes,
/// and the block documenting it, if any.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeFile<'text, const N: usize> {
    pub doc: Option<CodeBlock<'text>>,
    pub blocks: [CodeBlock<'text>; N],
}

/// Returns the block of each of `languages`, in that order, whatever their order in the file, and
/// its doc block. As [`parse_code_blocks_by_language`], the doc block optional.
pub fn parse_code_file<'text, const N: usize>(
    text: &'text str,
    languages: [&str; N],
) -> Result<CodeFile<'text, N>> {
    let (blocks, [doc]) = parse_code_blocks_by_language(text, languages, [DOC_BLOCK_LANGUAGE])?;
    Ok(CodeFile { doc, blocks })
}

/// The doc block of a file of code blocks, whatever the other blocks it holds: what can be shown
/// of a file without reading it as its kind.
pub fn doc_block(text: &str) -> Result<Option<CodeBlock<'_>>> {
    Ok(parse_code_blocks(text)?
        .into_iter()
        .find(|block| block.language == DOC_BLOCK_LANGUAGE))
}

/// Returns the block of each of `required`, then the block of each of `optional` if there is one,
/// each in the order asked, whatever their order in the file. A required block missing, a block
/// repeated or of a language asked for by neither is an error, as is text outside the blocks.
pub fn parse_code_blocks_by_language<'text, const N: usize, const M: usize>(
    text: &'text str,
    required: [&str; N],
    optional: [&str; M],
) -> Result<([CodeBlock<'text>; N], [Option<CodeBlock<'text>>; M])> {
    let languages: Vec<&str> = required.iter().chain(&optional).copied().collect();
    let mut found_by_language: Vec<Option<CodeBlock<'text>>> = vec![None; languages.len()];
    for block in parse_code_blocks(text)? {
        let Some(index) = languages
            .iter()
            .position(|language| *language == block.language)
        else {
            return Err(user_error!(
                "line {}: this file takes no `{}` block",
                block.opening_fence_line(),
                block.language
            )
            .fix(format!("its blocks are {}", list_languages(&languages))));
        };
        if let Some(first) = found_by_language[index] {
            return Err(user_error!(
                "line {}: a second `{}` block, after the one at line {}",
                block.opening_fence_line(),
                block.language,
                first.opening_fence_line()
            )
            .fix("merge the two blocks"));
        }
        found_by_language[index] = Some(block);
    }
    let optional_blocks = found_by_language.split_off(N);
    let required_blocks = found_by_language
        .iter()
        .zip(required)
        .map(|(block, language)| {
            block.ok_or_else(|| {
                user_error!("no `{language}` block")
                    .fix(format!("this file needs {}", list_languages(&required)))
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok((
        required_blocks
            .try_into()
            .map_err(|_| internal_error!("found {N} required languages but not as many blocks"))?,
        optional_blocks
            .try_into()
            .map_err(|_| internal_error!("found {M} optional languages but not as many slots"))?,
    ))
}

struct OpenBlock<'text> {
    language: &'text str,
    /// What opened it: a closing fence is of the same character, at least as long.
    fence: Fence,
    opening_fence_line: usize,
    code_start_in_bytes: usize,
}

fn parse_code_blocks(text: &str) -> Result<Vec<CodeBlock<'_>>> {
    let text = without_bom(text);
    let mut blocks = Vec::new();
    let mut open: Option<OpenBlock<'_>> = None;

    let mut offset_in_bytes = 0;
    let mut last_line_number = 0;
    for (index, line_with_ending) in text.split_inclusive('\n').enumerate() {
        let line_number = index + 1;
        last_line_number = line_number;
        let line_start_in_bytes = offset_in_bytes;
        offset_in_bytes += line_with_ending.len();
        let line = line_with_ending.trim();
        let fence = Fence::of(line_with_ending);
        let info = fence.map_or("", |fence| line[fence.length..].trim());

        match (&open, fence) {
            (None, Some(fence)) => {
                let Some(language) = info.split_whitespace().next() else {
                    return Err(user_error!(
                        "line {line_number}: a code block does not say its language"
                    )
                    .fix("write it after the opening fence, as in ```wgsl"));
                };
                open = Some(OpenBlock {
                    language,
                    fence,
                    opening_fence_line: line_number,
                    code_start_in_bytes: offset_in_bytes,
                });
            }
            (None, None) if !line.is_empty() => {
                return Err(user_error!("line {line_number}: text outside a code block")
                    .fix("move it into a block, as a comment of that block's language"));
            }
            (None, None) => {}
            (Some(block), Some(fence)) if fence.closes(block.fence) && info.is_empty() => {
                blocks.push(CodeBlock {
                    language: block.language,
                    code: text[block.code_start_in_bytes..line_start_in_bytes].trim_end(),
                    first_code_line: block.opening_fence_line + 1,
                });
                open = None;
            }
            // A fence that would close the block, saying a language, would open another block:
            // its own closing fence was most likely forgotten - or, in a doc, it is an example
            // the block's fence is too short to hold.
            (Some(block), Some(fence)) if fence.closes(block.fence) => {
                let error = not_closed_error(line_number, block);
                return Err(match block.language == DOC_BLOCK_LANGUAGE {
                    true => error.fix(format!(
                        "if it holds this fenced example, open it with a longer fence ({})",
                        block.fence.with_length(fence.length + 1)
                    )),
                    false => error,
                });
            }
            (Some(_), _) => {}
        }
    }

    match open {
        Some(block) => Err(not_closed_error(last_line_number, &block)),
        None => Ok(blocks),
    }
}

fn not_closed_error(line_number: usize, block: &OpenBlock<'_>) -> Error {
    user_error!(
        "line {line_number}: the code block opened at line {} is not closed",
        block.opening_fence_line
    )
    .fix(format!("close it with a line holding only {}", block.fence))
}

/// A line's code fence: 3 or more backticks or tildes, indented by 3 spaces at most.
#[derive(Clone, Copy, Debug)]
struct Fence {
    character: char,
    length: usize,
}

impl Fence {
    /// The fence `line` starts with, if any.
    fn of(line: &str) -> Option<Self> {
        let indentation = line.len() - line.trim_start_matches(' ').len();
        let line = &line[indentation..];
        let character = line
            .chars()
            .next()
            .filter(|first| matches!(first, '`' | '~'))?;
        let length = line.len() - line.trim_start_matches(character).len();
        (indentation <= 3 && length >= 3).then_some(Self { character, length })
    }

    /// Whether it closes a block `opening` opened.
    fn closes(self, opening: Fence) -> bool {
        self.character == opening.character && self.length >= opening.length
    }

    fn with_length(self, length: usize) -> Self {
        Self { length, ..self }
    }
}

/// As it is written.
impl std::fmt::Display for Fence {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.character.to_string().repeat(self.length))
    }
}

fn list_languages(languages: &[&str]) -> String {
    languages
        .iter()
        .map(|language| format!("`{language}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_block() {
        let text = "\n```wgsl\nHello Wgsl\n```\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("wgsl", "Hello Wgsl", 3)]
        );
    }

    #[test]
    fn several_blocks_keep_their_order_and_lines() {
        let text = "\n```wgsl\nHello Wgsl\n```\n\n\n```lua\nHello LUA\nSecond line\n```\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![
                block("wgsl", "Hello Wgsl", 3),
                block("lua", "Hello LUA\nSecond line", 8)
            ]
        );
    }

    #[test]
    fn fences_may_be_indented_by_3_spaces_at_most() {
        let text = "\n  ```wgsl\nHello Wgsl\n   ```\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("wgsl", "Hello Wgsl", 3)]
        );
        assert_error_at_line("\n    ```wgsl\nHello Wgsl\n```\n", 2);
    }

    /// Indented by 4 spaces, a fence is code: it closes nothing.
    #[test]
    fn a_fence_indented_by_4_spaces_is_code() {
        let text = "```md\n    ```\n```\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("md", "    ```", 2)]
        );
    }

    #[test]
    fn tildes_fence_a_block_closed_only_by_tildes() {
        let text = "~~~md\n```\n~~~\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("md", "```", 2)]
        );
    }

    #[test]
    fn a_closing_fence_may_have_trailing_spaces() {
        let text = "```wgsl\nHello Wgsl\n```  \n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("wgsl", "Hello Wgsl", 2)]
        );
    }

    #[test]
    fn the_language_is_the_first_word_of_the_info_string() {
        let text = "```wgsl title=\"Wander\"\nHello Wgsl\n```\n";
        assert_eq!(parse_code_blocks(text).unwrap()[0].language, "wgsl");
    }

    #[test]
    fn code_keeps_its_indentation_and_loses_its_trailing_blank_lines() {
        let text = "\n```wgsl\n Hello Wgsl\n\n   \n```\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("wgsl", " Hello Wgsl", 3)]
        );
    }

    #[test]
    fn an_empty_block() {
        let text = "```json5\n```\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("json5", "", 2)]
        );
    }

    #[test]
    fn blank_text_has_no_blocks() {
        for text in ["", "  ", " ", "\n       \n"] {
            assert_eq!(parse_code_blocks(text).unwrap(), vec![]);
        }
    }

    #[test]
    fn blank_lines_outside_blocks_are_allowed() {
        assert!(parse_code_blocks("\n   \n```wgsl\nHello Wgsl\n```\n").is_ok());
        assert!(parse_code_blocks("\n   \n```wgsl\nHello Wgsl\n```\n ").is_ok());
    }

    #[test]
    fn a_closing_fence_may_end_the_file() {
        assert!(parse_code_blocks("\n```wgsl\nHello Wgsl\n```").is_ok());
    }

    #[test]
    fn code_on_its_file_lines_puts_each_line_of_code_on_its_file_line() {
        let blocks = parse_code_blocks("\n\n```wgsl\nfirst\nsecond\n```\n").unwrap();
        let code = blocks[0].code_on_its_file_lines();
        assert_eq!(code.lines().nth(3), Some("first"));
        assert_eq!(code.lines().nth(4), Some("second"));
    }

    #[test]
    fn crlf_and_a_bom_give_the_same_blocks_as_lf() {
        let lf = "\n```wgsl\nfirst\nsecond\n```\n\n```lua\nthird\n```\n";
        let crlf = lf.replace('\n', "\r\n");
        let with_bom = format!("\u{feff}{lf}");

        let expected = parse_code_blocks(lf).unwrap();
        let from_crlf = parse_code_blocks(&crlf).unwrap();
        let from_bom = parse_code_blocks(&with_bom).unwrap();

        assert_eq!(from_bom, expected);
        assert_eq!(from_crlf.len(), expected.len());
        for (block, expected) in from_crlf.iter().zip(&expected) {
            assert_eq!(block.language, expected.language);
            assert_eq!(block.first_code_line, expected.first_code_line);
            assert_eq!(block.code.replace("\r\n", "\n"), expected.code);
        }
    }

    #[test]
    fn a_block_must_say_its_language() {
        assert_error_at_line("\n```\nunknown lang\n```\n", 2);
        assert_error_at_line("\n```wgsl\nHello Wgsl\n```\n\n```\nunknown lang\n```\n", 6);
    }

    #[test]
    fn text_outside_a_block_is_refused() {
        assert_error_at_line(
            "   \n  \n    This is illegal\n   ```wgsl\n    Hello Wgsl\n   ```\n",
            3,
        );
        assert_error_at_line(
            "   \n   ```wgsl\n    Hello Wgsl\n   ```\n    This is illegal\n",
            5,
        );
    }

    #[test]
    fn a_block_left_open_at_the_end_is_refused() {
        assert_error_at_line("\n```wgsl\nHello Wgsl\n ", 4);
        assert_error_at_line("\n```wgsl\nHello Wgsl", 3);
    }

    #[test]
    fn a_block_opening_inside_another_is_refused_where_it_opens() {
        assert_error_at_line("\n```wgsl\nHello Wgsl\n\n```lua\nHello LUA\n```\n", 5);
    }

    #[test]
    fn a_longer_fence_holds_shorter_fenced_code() {
        let text = "````md\nAn example:\n```wgsl\nfn f() {}\n```\n````\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("md", "An example:\n```wgsl\nfn f() {}\n```", 2)]
        );
    }

    #[test]
    fn a_block_closes_on_a_fence_longer_than_its_opening() {
        let text = "```md\ndoc\n`````\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("md", "doc", 2)]
        );
    }

    #[test]
    fn a_shorter_fence_neither_closes_a_block_nor_opens_one() {
        assert_error_at_line("````md\ndoc\n```\n", 3);
    }

    /// An example fenced like its doc block: the fix offers a longer fence.
    #[test]
    fn a_doc_block_holding_a_fence_as_long_is_told_to_open_with_a_longer_one() {
        let error =
            parse_code_blocks("```md\nAn example:\n```wgsl\nfn f() {}\n```\n```\n").unwrap_err();
        assert!(error.fixes().iter().any(|fix| fix.contains("````")));
    }

    #[test]
    fn code_blocks_by_language_come_in_the_order_asked_whatever_their_order_in_the_file() {
        let text = "```wgsl\nshader\n```\n```json5\n{}\n```\n";
        let ([json5, wgsl], []) =
            parse_code_blocks_by_language(text, ["json5", "wgsl"], []).unwrap();
        assert_eq!(json5.code, "{}");
        assert_eq!(wgsl.code, "shader");
    }

    #[test]
    fn code_blocks_by_language_refuse_a_missing_required_block() {
        assert!(
            parse_code_blocks_by_language("```json5\n{}\n```\n", ["json5", "wgsl"], []).is_err()
        );
    }

    #[test]
    fn an_optional_block_may_be_missing_or_there() {
        let without = "```json5\n{}\n```\n";
        let ([_], [missing]) = parse_code_blocks_by_language(without, ["json5"], ["md"]).unwrap();
        assert_eq!(missing, None);

        let with = "```md\ndoc\n```\n```json5\n{}\n```\n";
        let ([_], [found]) = parse_code_blocks_by_language(with, ["json5"], ["md"]).unwrap();
        assert_eq!(found.map(|block| block.code), Some("doc"));
    }

    #[test]
    fn code_blocks_by_language_refuse_a_repeated_block_at_its_line() {
        let text = "```json5\n{}\n```\n```wgsl\na\n```\n```wgsl\nb\n```\n";
        let required = parse_code_blocks_by_language(text, ["json5", "wgsl"], []).unwrap_err();
        let optional = parse_code_blocks_by_language(text, ["json5"], ["wgsl"]).unwrap_err();
        for message in [required.to_string(), optional.to_string()] {
            assert!(message.contains("line 7:"), "{message}");
        }
    }

    #[test]
    fn code_blocks_by_language_refuse_a_block_of_another_language_at_its_line() {
        let text = "```json5\n{}\n```\n```wgsl\na\n```\n```lua\nb\n```\n";
        let message = parse_code_blocks_by_language(text, ["json5", "wgsl"], ["md"])
            .unwrap_err()
            .to_string();
        assert!(message.contains("line 7:"), "{message}");
    }

    #[test]
    fn a_code_file_may_hold_a_doc_block() {
        let text = "````md\nDoc with\n```wgsl\nexample\n```\n````\n```wgsl\nshader\n```\n";
        let file = parse_code_file(text, ["wgsl"]).unwrap();
        assert_eq!(file.blocks[0].code, "shader");
        assert!(file.doc.unwrap().code.contains("example"));
        assert_eq!(doc_block(text).unwrap(), file.doc);
    }

    #[test]
    fn the_doc_block_of_a_file_without_one_is_none() {
        assert_eq!(doc_block("```wgsl\nshader\n```\n").unwrap(), None);
    }

    fn block<'text>(
        language: &'text str,
        code: &'text str,
        first_code_line: usize,
    ) -> CodeBlock<'text> {
        CodeBlock {
            language,
            code,
            first_code_line,
        }
    }

    #[track_caller]
    fn assert_error_at_line(text: &str, line: usize) {
        let message = parse_code_blocks(text).unwrap_err().to_string();
        assert!(
            message.contains(&format!("line {line}:")),
            "expected line {line}, got: {message}"
        );
    }
}
