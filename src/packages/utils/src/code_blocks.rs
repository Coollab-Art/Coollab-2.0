//! Files made only of markdown-style fenced code blocks (a particle rule's ```json5 and ```wgsl).
//! Nothing but blank lines may stand outside a block, and the parser knows no language: each kind
//! of file says which blocks it takes, with [`exactly_code_blocks`].

use crate::{Result, internal_error, user_error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeBlock<'text> {
    /// The opening fence's info string: `wgsl` for ```wgsl.
    pub language: &'text str,
    /// Its trailing blank lines trimmed.
    pub code: &'text str,
    /// The file's 1-based line of the block's first code line, the one after its opening fence.
    pub first_line: usize,
}

impl CodeBlock<'_> {
    /// The file's line of a 1-based line inside the block, as a diagnostic of its code reports it.
    pub fn file_line(&self, line_in_block: usize) -> usize {
        self.first_line + line_in_block - 1
    }

    fn fence_line(&self) -> usize {
        self.first_line - 1
    }
}

/// Does not support markdown comments: a file is only its blocks.
pub fn parse_code_blocks(text: &str) -> Result<Vec<CodeBlock<'_>>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut blocks = Vec::new();
    // The open block's language, the line of its opening fence and the offset of its code.
    let mut open: Option<(&str, usize, usize)> = None;

    let mut offset = 0;
    for (index, line_with_ending) in text.split_inclusive('\n').enumerate() {
        let line_number = index + 1;
        let line_start = offset;
        offset += line_with_ending.len();
        let line = line_with_ending.trim();

        match open {
            None if line.starts_with("```") => {
                let language = line.trim_start_matches("```").trim();
                if language.is_empty() {
                    return Err(user_error!("line {line_number}: a code block does not say its language").fix("write it after the opening fence, as in ```wgsl"));
                }
                open = Some((language, line_number, offset));
            }
            None if !line.is_empty() => {
                return Err(user_error!("line {line_number}: text outside a code block").fix("move it into a block, as a comment of that block's language"));
            }
            None => {}
            Some((language, fence_line, code_start)) if line == "```" => {
                blocks.push(CodeBlock {
                    language,
                    code: text[code_start..line_start].trim_end(),
                    first_line: fence_line + 1,
                });
                open = None;
            }
            Some((_, fence_line, _)) if line.starts_with("```") => {
                return Err(not_closed(line_number, fence_line));
            }
            Some(_) => {}
        }
    }

    match open {
        Some((_, fence_line, _)) => Err(not_closed(text.lines().count(), fence_line)),
        None => Ok(blocks),
    }
}

fn not_closed(line_number: usize, fence_line: usize) -> crate::Error {
    user_error!("line {line_number}: the code block opened at line {fence_line} is not closed").fix("close it with a line holding only ```")
}

/// Each of `languages` exactly once, in that order, whatever their order in the file: a block
/// missing, repeated or of another language is an error.
pub fn exactly_code_blocks<'blocks, 'text, const N: usize>(
    blocks: &'blocks [CodeBlock<'text>],
    languages: [&str; N],
) -> Result<[&'blocks CodeBlock<'text>; N]> {
    let mut found: [Option<&CodeBlock<'text>>; N] = [None; N];
    for block in blocks {
        let Some(index) = languages.iter().position(|language| *language == block.language) else {
            return Err(user_error!("line {}: this file takes no `{}` block", block.fence_line(), block.language).fix(format!("its blocks are {}", list_languages(&languages))));
        };
        if let Some(first) = found[index] {
            return Err(user_error!("line {}: a second `{}` block, after the one at line {}", block.fence_line(), block.language, first.fence_line()).fix("merge the two blocks"));
        }
        found[index] = Some(block);
    }
    let found = found
        .iter()
        .zip(languages)
        .map(|(block, language)| block.ok_or_else(|| user_error!("no `{language}` block").fix(format!("this file needs {}", list_languages(&languages)))))
        .collect::<Result<Vec<_>>>()?;
    found.try_into().map_err(|_| internal_error!("one block per language"))
}

fn list_languages(languages: &[&str]) -> String {
    languages.iter().map(|language| format!("`{language}`")).collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block<'text>(language: &'text str, code: &'text str, first_line: usize) -> CodeBlock<'text> {
        CodeBlock { language, code, first_line }
    }

    #[track_caller]
    fn assert_error_at_line(text: &str, line: usize) {
        let message = parse_code_blocks(text).unwrap_err().to_string();
        assert!(message.contains(&format!("line {line}:")), "expected line {line}, got: {message}");
    }

    #[test]
    fn a_single_block() {
        let text = "\n```wgsl\nHello Wgsl\n```\n";
        assert_eq!(parse_code_blocks(text).unwrap(), vec![block("wgsl", "Hello Wgsl", 3)]);
    }

    #[test]
    fn several_blocks_keep_their_order_and_lines() {
        let text = "\n```wgsl\nHello Wgsl\n```\n\n\n```lua\nHello LUA\nSecond line\n```\n";
        assert_eq!(
            parse_code_blocks(text).unwrap(),
            vec![block("wgsl", "Hello Wgsl", 3), block("lua", "Hello LUA\nSecond line", 8)]
        );
    }

    #[test]
    fn fences_may_be_indented() {
        let text = "\n  ```wgsl\nHello Wgsl\n        ```\n";
        assert_eq!(parse_code_blocks(text).unwrap(), vec![block("wgsl", "Hello Wgsl", 3)]);
    }

    #[test]
    fn a_closing_fence_may_have_trailing_spaces() {
        let text = "```wgsl\nHello Wgsl\n```  \n";
        assert_eq!(parse_code_blocks(text).unwrap(), vec![block("wgsl", "Hello Wgsl", 2)]);
    }

    #[test]
    fn code_keeps_its_indentation_and_loses_its_trailing_blank_lines() {
        let text = "\n```wgsl\n Hello Wgsl\n\n   \n```\n";
        assert_eq!(parse_code_blocks(text).unwrap(), vec![block("wgsl", " Hello Wgsl", 3)]);
    }

    #[test]
    fn an_empty_block() {
        let text = "```json5\n```\n";
        assert_eq!(parse_code_blocks(text).unwrap(), vec![block("json5", "", 2)]);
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
        assert!(parse_code_blocks("\n```wgsl\nHello Wgsl\n```").is_ok());
    }

    #[test]
    fn file_line_maps_a_line_of_the_block_to_the_file() {
        let blocks = parse_code_blocks("\n\n```wgsl\nfirst\nsecond\n```\n").unwrap();
        assert_eq!(blocks[0].file_line(1), 4);
        assert_eq!(blocks[0].file_line(2), 5);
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
            assert_eq!(block.first_line, expected.first_line);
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
        assert_error_at_line("   \n  \n    This is illegal\n    ```wgsl\n    Hello Wgsl\n    ```\n", 3);
        assert_error_at_line("   \n    ```wgsl\n    Hello Wgsl\n    ```\n    This is illegal\n", 5);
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
    fn exactly_code_blocks_accepts_any_order() {
        let blocks = parse_code_blocks("```wgsl\nshader\n```\n```json5\n{}\n```\n").unwrap();
        let [json5, wgsl] = exactly_code_blocks(&blocks, ["json5", "wgsl"]).unwrap();
        assert_eq!(json5.code, "{}");
        assert_eq!(wgsl.code, "shader");
    }

    #[test]
    fn exactly_code_blocks_refuses_a_missing_block() {
        let blocks = parse_code_blocks("```json5\n{}\n```\n").unwrap();
        assert!(exactly_code_blocks(&blocks, ["json5", "wgsl"]).is_err());
    }

    #[test]
    fn exactly_code_blocks_refuses_a_repeated_block_at_its_line() {
        let blocks = parse_code_blocks("```json5\n{}\n```\n```wgsl\na\n```\n```wgsl\nb\n```\n").unwrap();
        let message = exactly_code_blocks(&blocks, ["json5", "wgsl"]).unwrap_err().to_string();
        assert!(message.contains("line 7:"), "{message}");
    }

    #[test]
    fn exactly_code_blocks_refuses_a_block_of_another_language_at_its_line() {
        let blocks = parse_code_blocks("```json5\n{}\n```\n```wgsl\na\n```\n```lua\nb\n```\n").unwrap();
        let message = exactly_code_blocks(&blocks, ["json5", "wgsl"]).unwrap_err().to_string();
        assert!(message.contains("line 7:"), "{message}");
    }
}
