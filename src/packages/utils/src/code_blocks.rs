//! Files made only of markdown-style fenced code blocks, such as one ```json5 block and one
//! ```wgsl block. Nothing but blank lines may stand outside a block, and the parser knows no
//! language: each kind of file names the blocks it takes, with [`parse_exact_code_blocks`].

use crate::{Error, Result, internal_error, user_error, without_bom};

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

/// Returns the block of each of `languages`, in that order, whatever their order in the file. A
/// block missing, repeated or of another language is an error, as is text outside the blocks.
pub fn parse_exact_code_blocks<'text, const N: usize>(
    text: &'text str,
    languages: [&str; N],
) -> Result<[CodeBlock<'text>; N]> {
    let mut found_by_language: [Option<CodeBlock<'text>>; N] = [None; N];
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
    let blocks = found_by_language
        .iter()
        .zip(languages)
        .map(|(block, language)| {
            block.ok_or_else(|| {
                user_error!("no `{language}` block")
                    .fix(format!("this file needs {}", list_languages(&languages)))
            })
        })
        .collect::<Result<Vec<_>>>()?;
    blocks
        .try_into()
        .map_err(|_| internal_error!("found {N} languages but not as many blocks"))
}

struct OpenBlock<'text> {
    language: &'text str,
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

        match &open {
            None if line.starts_with("```") => {
                let Some(language) = line.trim_start_matches("```").split_whitespace().next()
                else {
                    return Err(user_error!(
                        "line {line_number}: a code block does not say its language"
                    )
                    .fix("write it after the opening fence, as in ```wgsl"));
                };
                open = Some(OpenBlock {
                    language,
                    opening_fence_line: line_number,
                    code_start_in_bytes: offset_in_bytes,
                });
            }
            None if !line.is_empty() => {
                return Err(user_error!("line {line_number}: text outside a code block")
                    .fix("move it into a block, as a comment of that block's language"));
            }
            None => {}
            Some(block) if line == "```" => {
                blocks.push(CodeBlock {
                    language: block.language,
                    code: text[block.code_start_in_bytes..line_start_in_bytes].trim_end(),
                    first_code_line: block.opening_fence_line + 1,
                });
                open = None;
            }
            Some(block) if line.starts_with("```") => {
                return Err(not_closed_error(line_number, block.opening_fence_line));
            }
            Some(_) => {}
        }
    }

    match open {
        Some(block) => Err(not_closed_error(last_line_number, block.opening_fence_line)),
        None => Ok(blocks),
    }
}

fn not_closed_error(line_number: usize, opening_fence_line: usize) -> Error {
    user_error!(
        "line {line_number}: the code block opened at line {opening_fence_line} is not closed"
    )
    .fix("close it with a line holding only ```")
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
    fn fences_may_be_indented() {
        let text = "\n  ```wgsl\nHello Wgsl\n        ```\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("wgsl", "Hello Wgsl", 3)]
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
            "   \n  \n    This is illegal\n    ```wgsl\n    Hello Wgsl\n    ```\n",
            3,
        );
        assert_error_at_line(
            "   \n    ```wgsl\n    Hello Wgsl\n    ```\n    This is illegal\n",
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
    fn exact_code_blocks_come_in_the_order_asked_whatever_their_order_in_the_file() {
        let text = "```wgsl\nshader\n```\n```json5\n{}\n```\n";
        let [json5, wgsl] = parse_exact_code_blocks(text, ["json5", "wgsl"]).unwrap();
        assert_eq!(json5.code, "{}");
        assert_eq!(wgsl.code, "shader");
    }

    #[test]
    fn exact_code_blocks_refuse_a_missing_block() {
        assert!(parse_exact_code_blocks("```json5\n{}\n```\n", ["json5", "wgsl"]).is_err());
    }

    #[test]
    fn exact_code_blocks_refuse_a_repeated_block_at_its_line() {
        let text = "```json5\n{}\n```\n```wgsl\na\n```\n```wgsl\nb\n```\n";
        let message = parse_exact_code_blocks(text, ["json5", "wgsl"])
            .unwrap_err()
            .to_string();
        assert!(message.contains("line 7:"), "{message}");
    }

    #[test]
    fn exact_code_blocks_refuse_a_block_of_another_language_at_its_line() {
        let text = "```json5\n{}\n```\n```wgsl\na\n```\n```lua\nb\n```\n";
        let message = parse_exact_code_blocks(text, ["json5", "wgsl"])
            .unwrap_err()
            .to_string();
        assert!(message.contains("line 7:"), "{message}");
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
