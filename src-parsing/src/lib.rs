#[derive(Clone, Debug, PartialEq)]
pub struct CodeBlock {
    pub language: String,
    pub code: String, // TODO use a ref inside the original text block?
                      // TODO // pub starting_line: u32, //  Useful for error messages of language inside the block to use proper line number
}

#[derive(Clone, Debug, PartialEq)]
pub enum ParseCodeBlocksError {
    CodeOutsideOfABlock { line_nb: usize },
    CodeBlockNotClosed { line_nb: usize },
    MissingLanguageSpecifier { line_nb: usize },
}

/// NB: does not support markdown comments
pub fn parse_code_blocks(text: &str) -> Result<Vec<CodeBlock>, ParseCodeBlocksError> {
    let mut blocks = Vec::new();

    let mut in_block = false;
    let mut language = String::new();
    let mut code = String::new();

    for (idx, line) in text.lines().enumerate() {
        let line_nb = idx + 1;
        let trimmed = line.trim_start();

        // Opening fence: ```lang
        if !in_block && trimmed.starts_with("```") {
            let rest = trimmed.trim_start_matches("```").trim();
            language = rest.to_string();
            if language.is_empty() {
                return Err(ParseCodeBlocksError::MissingLanguageSpecifier { line_nb });
            }
            in_block = true;
            continue;
        }

        // Closing fence: ```
        if in_block && trimmed == "```" {
            blocks.push(CodeBlock {
                language,
                code: code.trim_end().to_string(),
            });
            language = String::new();
            code.clear();
            in_block = false;
            continue;
        }

        // Accumulate code inside a block
        if in_block {
            code.push_str(line);
            code.push('\n');
        }

        // Error checking
        if in_block && trimmed.starts_with("```") {
            return Err(ParseCodeBlocksError::CodeBlockNotClosed { line_nb });
        }
        if !in_block && !trimmed.is_empty() {
            return Err(ParseCodeBlocksError::CodeOutsideOfABlock { line_nb });
        }
    }

    if in_block {
        return Err(ParseCodeBlocksError::CodeBlockNotClosed {
            line_nb: text.lines().count(),
        });
    }

    Ok(blocks)
}

// enum ParseWgslFunctionError {}

// struct Function {}

// fn parse_wgsl_function(text: &str) -> Result<Vec<Function>, ParseWgslFunctionError> {}
