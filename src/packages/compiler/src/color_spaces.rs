// TODO(Compiler) WIP module - color-space conversion code parsing.

#![expect(dead_code, reason = "WIP module with no callers yet")]

struct ColorSpace {}

struct Code {
    main_function_body: String,
    helper_code: String,
}

struct Conversion {
    wgsl: Code,
    lua: Code,
}

struct ParseResult {}

fn parse(_file: &str) {}

#[cfg(test)]
mod tests {
    #[test]
    fn parsing() {}
}
