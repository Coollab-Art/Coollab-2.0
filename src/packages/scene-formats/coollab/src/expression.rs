//! A Math Expression: a line of WGSL typed on its UiNode (`a * sin(b)`), compiled as the Brick it
//! makes - a generator whose inputs are the names it reads, each a `Number`, and whose one output
//! is what it returns, of the type the user picks. Its text is stored on the UiNode, never as a
//! scene of the project; the scene is made anew from it wherever it is placed. WGSL rather than
//! an evaluator of its own, so it runs wherever a Brick does, per pixel included, with one
//! meaning (`HirMathExpression` stays the ISF render size's, which the CPU evaluates).

use crate::brick::BrickText;
use compiler::{SharedModuleResolver, wgsl_type_of};
use scene_format::{Scene, SceneHashes, SceneId};
use serde::{Deserialize, Serialize};
use slots::{Encoding, Interface, SlotId, ValueType};
use utils::{OptionExt, Result, session_hash, user_error};

/// What a Math Expression UiNode is: its code, and the type of what it returns.
#[derive(Clone, Debug, Hash, PartialEq, Serialize, Deserialize)]
pub struct ExpressionDeclaration {
    /// One WGSL expression, reading each of its inputs by its name.
    pub code: String,
    pub returns: ValueType,
}

/// The id of a Math Expression's one output: the WGSL function its code is the body of.
const EXPRESSION_OUTPUT: &str = "main";

impl ExpressionDeclaration {
    /// The types a Math Expression may return: the numbers and vectors of floats.
    pub fn returnable_types() -> impl Iterator<Item = ValueType> {
        <ValueType as strum::IntoEnumIterator>::iter()
            .filter(|value_type| value_type.is_arithmetic())
    }

    /// Its inputs, the names its code reads in the order it first reads them: every name that is
    /// neither called, nor a member of a value (`.x`), nor a WGSL word. A user error for a name of
    /// a WGSL builtin read without being called, and one no input may be named.
    pub fn inputs(&self) -> Result<Vec<SlotId>> {
        let mut inputs: Vec<SlotId> = Vec::new();
        for (_, name) in read_names(&self.code)? {
            if inputs.iter().any(|input| input.as_str() == name) {
                continue;
            }
            let input = SlotId::new(name)
                .map_err(|error| error.context(format!("the expression reads '{name}'")))?;
            inputs.push(input);
        }
        Ok(inputs)
    }

    /// Its pins: those of the Brick it makes.
    pub fn interface(&self) -> Result<Interface> {
        let text = BrickText::new(self.brick_text()?);
        Ok(text
            .parse()?
            .brick(&SharedModuleResolver::none())?
            .interface())
    }

    /// The scene a graph places for it, named `name`. Its id, and what its compiles are cached
    /// by, are those of its declaration: two UiNodes of one expression share its compile.
    pub fn scene(&self, name: &str) -> Result<Scene> {
        let hash = session_hash(self);
        let source = BrickText::new(self.brick_text()?).with_modules(SharedModuleResolver::none());
        Ok(Scene::from_source(
            SceneId::from_raw(hash),
            name,
            SceneHashes::of_whole_source(hash),
            source,
        ))
    }

    /// The Brick file it makes: each name its code reads an input it calls.
    fn brick_text(&self) -> Result<String> {
        if self.code.contains('`') {
            return Err(user_error!("the expression holds a '`'").fix("remove it"));
        }
        let mut code = self.code.clone();
        // From the last, so the ranges before stay where they were.
        for (range, _) in read_names(&self.code)?.into_iter().rev() {
            code.insert_str(range.end, "()");
        }
        let inputs: String = (self.inputs()?.iter())
            .map(|input| format!("{{id: \"{input}\", type: \"Number\"}}, "))
            .collect();
        let returns = self.returns;
        let encoding = Encoding::of_shader_value(returns)
            .with_internal_context(|| format!("a shader value of {returns:?}"))?;
        let wgsl_type = wgsl_type_of(&encoding)?;
        // The code on lines of its own, so a `//` comment ends with its line.
        Ok(format!(
            r#"
```json5
{{
    inputs: [{inputs}],
    outputs: [{{id: "{EXPRESSION_OUTPUT}", type: "{returns:?}", role: "generator.output"}}],
}}
```

```wgsl
fn {EXPRESSION_OUTPUT}() -> {wgsl_type} {{
    return (
{code}
    );
}}
```
"#
        ))
    }
}

/// Each name `code` reads as an input, with where it is: the identifiers neither called (followed
/// by a `(`), nor members (after a `.`), nor WGSL words, nor in a number literal (`1e-3`) or a
/// comment.
fn read_names(code: &str) -> Result<Vec<(std::ops::Range<usize>, &str)>> {
    let bytes = code.as_bytes();
    let mut names = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let starts_a_number = byte.is_ascii_digit()
            || (byte == b'.' && bytes.get(index + 1).is_some_and(u8::is_ascii_digit));
        if starts_a_number {
            index = number_end(bytes, index);
            continue;
        }
        if bytes[index..].starts_with(b"//") {
            index = (code[index..].find('\n')).map_or(bytes.len(), |end| index + end);
            continue;
        }
        if bytes[index..].starts_with(b"/*") {
            index = (code[index..].find("*/")).map_or(bytes.len(), |end| index + end + 2);
            continue;
        }
        if !(byte.is_ascii_alphabetic() || byte == b'_') {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
        {
            index += 1;
        }
        let name = &code[start..index];
        let before = code[..start].trim_end().chars().next_back();
        let after = code[index..].trim_start().chars().next();
        if before == Some('.') || after == Some('(') || WGSL_WORDS.contains(&name) {
            continue;
        }
        if WGSL_FUNCTIONS.contains(&name) || name == EXPRESSION_OUTPUT {
            return Err(
                user_error!("the expression reads '{name}', a WGSL function").fix(format!(
                    "call it, `{name}(...)`, or name the value otherwise"
                )),
            );
        }
        names.push((start..index, name));
    }
    Ok(names)
}

/// Where the number literal starting at `start` ends: its digits, its point, its exponent and its
/// sign, its suffix (`1.5e-3f`, `0x1F`, `2u`).
fn number_end(bytes: &[u8], start: usize) -> usize {
    let is_hex = bytes[start..].starts_with(b"0x") || bytes[start..].starts_with(b"0X");
    let mut index = start + 1;
    while index < bytes.len() {
        let byte = bytes[index];
        let is_exponent_sign =
            (byte == b'+' || byte == b'-') && !is_hex && matches!(bytes[index - 1], b'e' | b'E');
        if !(byte.is_ascii_alphanumeric() || byte == b'.' || byte == b'_' || is_exponent_sign) {
            break;
        }
        index += 1;
    }
    index
}

/// The WGSL words an expression may name without calling: its literals, its types (`vec2<f32>`).
const WGSL_WORDS: &[&str] = &[
    "true", "false", "bool", "f16", "f32", "i32", "u32", "vec2", "vec3", "vec4", "mat2x2",
    "mat2x3", "mat2x4", "mat3x2", "mat3x3", "mat3x4", "mat4x2", "mat4x3", "mat4x4", "array",
];

/// The WGSL builtin functions: an input of one of their names would declare a function of it.
const WGSL_FUNCTIONS: &[&str] = &[
    "abs",
    "acos",
    "acosh",
    "all",
    "any",
    "asin",
    "asinh",
    "atan",
    "atan2",
    "atanh",
    "ceil",
    "clamp",
    "cos",
    "cosh",
    "cross",
    "degrees",
    "determinant",
    "distance",
    "dot",
    "exp",
    "exp2",
    "faceForward",
    "floor",
    "fma",
    "fract",
    "frexp",
    "inverseSqrt",
    "ldexp",
    "length",
    "log",
    "log2",
    "max",
    "min",
    "mix",
    "modf",
    "normalize",
    "pow",
    "radians",
    "reflect",
    "refract",
    "round",
    "saturate",
    "select",
    "sign",
    "sin",
    "sinh",
    "smoothstep",
    "sqrt",
    "step",
    "tan",
    "tanh",
    "transpose",
    "trunc",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn expression(code: &str) -> ExpressionDeclaration {
        ExpressionDeclaration {
            code: code.to_owned(),
            returns: ValueType::Number,
        }
    }

    fn input_names(code: &str) -> Vec<String> {
        (expression(code).inputs().unwrap().iter())
            .map(|input| input.as_str().to_owned())
            .collect()
    }

    #[test]
    fn its_inputs_are_the_names_it_reads_once_each_in_order() {
        assert_eq!(input_names("b * sin(a) + b"), ["b", "a"]);
    }

    #[test]
    fn a_member_a_number_or_a_type_is_no_input() {
        assert_eq!(
            input_names("vec2<f32>(p.x, 1.5e-3) + vec2f(0x1F, 2.) * .5"),
            ["p"]
        );
    }

    #[test]
    fn a_builtin_read_without_being_called_is_refused() {
        assert!(expression("length * 2.0").inputs().is_err());
    }

    #[test]
    fn a_name_no_input_may_have_is_refused() {
        assert!(expression("Speed * 2.0").inputs().is_err());
    }

    #[test]
    fn its_pins_are_a_number_per_name_and_what_it_returns() {
        let declaration = ExpressionDeclaration {
            code: "vec2f(a, b)".to_owned(),
            returns: ValueType::Position2D,
        };
        let interface = declaration.interface().unwrap();
        assert_eq!(interface.inputs.len(), 2);
        assert_eq!(interface.outputs.len(), 1);
    }

    #[test]
    fn a_comment_ends_with_its_line() {
        assert!(expression("a // half\n * 0.5").interface().is_ok());
    }
}
