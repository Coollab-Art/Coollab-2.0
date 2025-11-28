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

fn parse(file: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parsing() {}
}
