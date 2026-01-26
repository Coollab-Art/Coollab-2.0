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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing_code_blocks() {
        // Single language
        assert_eq!(
            parse_code_blocks(
                r"
```wgsl
Hello Wgsl
```
"
            ),
            Ok(vec![CodeBlock {
                language: "wgsl".to_owned(),
                code: "Hello Wgsl".to_owned()
            },])
        );

        // Several languages
        assert_eq!(
            parse_code_blocks(
                r"
```wgsl
Hello Wgsl
```

```lua
Hello LUA
```
"
            ),
            Ok(vec![
                CodeBlock {
                    language: "wgsl".to_owned(),
                    code: "Hello Wgsl".to_owned()
                },
                CodeBlock {
                    language: "lua".to_owned(),
                    code: "Hello LUA".to_owned()
                },
            ])
        );

        // Whitespaces in ```
        assert_eq!(
            parse_code_blocks(
                r"
  ```wgsl
Hello Wgsl
        ```
"
            ),
            Ok(vec![CodeBlock {
                language: "wgsl".to_owned(),
                code: "Hello Wgsl".to_owned()
            },])
        );

        // Whitespaces in code block
        assert_eq!(
            parse_code_blocks(
                r"
```wgsl
 Hello Wgsl
```
"
            ),
            Ok(vec![CodeBlock {
                language: "wgsl".to_owned(),
                code: " Hello Wgsl".to_owned()
            },])
        );

        // No code blocks
        assert_eq!(parse_code_blocks(r""), Ok(vec![]));
        // No code blocks
        assert_eq!(parse_code_blocks(r"  "), Ok(vec![]));
        // No code blocks
        assert_eq!(parse_code_blocks(r" "), Ok(vec![]));
        // No code blocks
        assert_eq!(
            parse_code_blocks(
                r"
       
"
            ),
            Ok(vec![])
        );

        // Error: missing language specifier
        assert_eq!(
            parse_code_blocks(
                r"
```
unknown lang
```
"
            ),
            Err(ParseCodeBlocksError::MissingLanguageSpecifier { line_nb: 2 })
        );

        // Error: missing language specifier
        assert_eq!(
            parse_code_blocks(
                r"
```wgsl
Hello Wgsl
```

```
unknown lang
```
"
            ),
            Err(ParseCodeBlocksError::MissingLanguageSpecifier { line_nb: 6 })
        );

        // Error: code outside of a block
        assert_eq!(
            parse_code_blocks(
                r"   
  
    This is illegal
    ```wgsl
    Hello Wgsl
    ```
"
            ),
            Err(ParseCodeBlocksError::CodeOutsideOfABlock { line_nb: 3 })
        );

        // Error: code outside of a block
        assert_eq!(
            parse_code_blocks(
                r"   
    ```wgsl
    Hello Wgsl
    ```
    This is illegal
"
            ),
            Err(ParseCodeBlocksError::CodeOutsideOfABlock { line_nb: 5 })
        );

        // Whitespaces outside of a code block is not an error
        assert!(
            parse_code_blocks(
                r"
   
```wgsl
Hello Wgsl
```
"
            )
            .is_ok()
        );

        // Whitespaces outside of a code block is not an error
        assert!(
            parse_code_blocks(
                r"
   
```wgsl
Hello Wgsl
```
 "
            )
            .is_ok()
        );

        // Whitespaces outside of a code block is not an error
        assert!(
            parse_code_blocks(
                r"
```wgsl
Hello Wgsl
```"
            )
            .is_ok()
        );

        // Error: code block not closed
        assert_eq!(
            parse_code_blocks(
                r"
```wgsl
Hello Wgsl
 "
            ),
            Err(ParseCodeBlocksError::CodeBlockNotClosed { line_nb: 4 })
        );

        // Error: code block not closed
        assert_eq!(
            parse_code_blocks(
                r"
```wgsl
Hello Wgsl"
            ),
            Err(ParseCodeBlocksError::CodeBlockNotClosed { line_nb: 3 })
        );

        // Error: code block not closed
        assert_eq!(
            parse_code_blocks(
                r"
```wgsl
Hello Wgsl

```lua
Hello LUA
```
"
            ),
            Err(ParseCodeBlocksError::CodeBlockNotClosed { line_nb: 5 })
        );
    }

    #[test]
    fn parsing_wgsl_functions() {
        assert_eq!(
            parse_wgsl_functions(
                r"
fn test() {
   int x;
}
"
            ),
            Ok(vec![Function {
                name: "test",
                implem: r"
fn test() {
   int x;
}
"
            }])
        );
    }
}
