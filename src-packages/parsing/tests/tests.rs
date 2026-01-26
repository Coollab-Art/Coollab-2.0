use parsing::*;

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
