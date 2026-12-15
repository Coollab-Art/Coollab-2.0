//! A Math Expression: a line of WGSL typed on its UiNode (`a * sin(b)`), placed as the Brick it
//! makes - a generator whose inputs are the names it reads, each a `Number`, and whose one output
//! is what it returns, of the type the user picks. No project holds its scene: each declaration
//! makes its own. See `363-Math Expression.md`.

use crate::brick::BrickText;
use compiler::{SharedModuleResolver, is_wgsl_word, wgsl_type_of};
use derivative::Derivative;
use scene_format::{Scene, SceneHashes, SceneId};
use serde::{Deserialize, Serialize};
use slots::{Encoding, Interface, SlotId, ValueType};
use std::ops::Range;
use std::sync::{Arc, OnceLock};
use strum::IntoEnumIterator;
use utils::{OptionExt, Result, ResultExt, blank_comments, session_hash, user_error};

/// What a Math Expression UiNode is: its code, and the type of what it returns.
#[derive(Clone, Derivative, Serialize, Deserialize)]
#[derivative(Debug, Hash, PartialEq)]
pub struct ExpressionDeclaration {
    /// One WGSL expression, reading each of its inputs by its name.
    code: String,
    returns: ValueType,
    /// The scene it makes, made once however many times its pins are asked for: shared by its
    /// clones, and made anew by an edit, which makes a new declaration.
    #[serde(skip)]
    #[derivative(Debug = "ignore", Hash = "ignore", PartialEq = "ignore")]
    scene: Arc<OnceLock<Result<Scene>>>,
}

/// The id of a Math Expression's one output: the WGSL function its code is the body of.
const EXPRESSION_OUTPUT: &str = "main";

impl ExpressionDeclaration {
    pub fn new(code: impl Into<String>, returns: ValueType) -> Self {
        Self {
            code: code.into(),
            returns,
            scene: Arc::default(),
        }
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn returns(&self) -> ValueType {
        self.returns
    }

    /// Whether a Math Expression may return a `value_type`: a number or a vector of floats.
    pub fn can_return(value_type: ValueType) -> bool {
        value_type.is_arithmetic()
    }

    pub fn returnable_types() -> impl Iterator<Item = ValueType> {
        ValueType::iter().filter(|value_type| Self::can_return(*value_type))
    }

    /// Its pins: those of the Brick it makes, one Number input per name its code reads.
    pub fn interface(&self) -> Result<Interface> {
        Ok(self
            .made_scene()?
            .interface()
            .ready_or_error()?
            .as_ref()
            .clone())
    }

    /// The scene a graph places for it, identified as `id`: its placement's own.
    pub fn scene(&self, id: SceneId) -> Result<Scene> {
        Ok(self.made_scene()?.with_id(id))
    }

    /// The scene it makes, made once however many times it is asked for. What its compiles are
    /// cached by is a hash of its declaration, for the session: no project stores it. So is its
    /// id, which [`Self::scene`] replaces by its placement's.
    fn made_scene(&self) -> Result<Scene> {
        let made = self.scene.get_or_init(|| {
            let hash = session_hash(self);
            let source =
                BrickText::new(self.brick_text()?).with_modules(SharedModuleResolver::none());
            Ok(Scene::from_source(
                SceneId::from_raw(hash),
                "Math Expression",
                SceneHashes::of_whole_source(hash),
                source,
            ))
        });
        made.clone()
    }

    /// The Brick file it makes: each name its code reads an input it calls. Its code loses its
    /// comments, which the names are read around.
    fn brick_text(&self) -> Result<String> {
        if self.code.contains('`') {
            return Err(user_error!("the expression holds a '`'").fix("remove it"));
        }
        let code = blank_comments(&self.code);
        let reads = input_reads(&code)?;
        let inputs: String = (inputs_of(&reads)?.iter())
            .map(|input| format!("{{id: \"{input}\", type: \"Number\"}}, "))
            .collect();
        let mut called = code.clone();
        // From the last, so the ranges before stay where they were.
        for (range, _) in reads.iter().rev() {
            called.insert_str(range.end, "()");
        }
        let returns = serde_json::to_string(&self.returns)
            .with_internal_context(|| format!("writing the name of {:?}", self.returns))?;
        let encoding = Encoding::of_shader_value(self.returns)
            .with_internal_context(|| format!("a shader value of {:?}", self.returns))?;
        let wgsl_type = wgsl_type_of(&encoding)?;
        Ok(format!(
            r#"
```json5
{{
    inputs: [{inputs}],
    outputs: [{{id: "{EXPRESSION_OUTPUT}", type: {returns}, role: "generator.output"}}],
}}
```

```wgsl
fn {EXPRESSION_OUTPUT}() -> {wgsl_type} {{
    return (
{called}
    );
}}
```
"#
        ))
    }
}

/// The inputs `reads` reads, each once, in the order they are first read. A user error for a name
/// no input may have.
fn inputs_of(reads: &[(Range<usize>, &str)]) -> Result<Vec<SlotId>> {
    let mut inputs: Vec<SlotId> = Vec::new();
    for (_, name) in reads {
        if inputs.iter().any(|input| input.as_str() == *name) {
            continue;
        }
        inputs.push(SlotId::new(*name).with_context(|| format!("the expression reads '{name}'"))?);
    }
    Ok(inputs)
}

/// Each name `code`, its comments blanked, reads as an input, with where it is: the identifiers
/// neither called (followed by a `(`), nor a type's (followed by a `<`), nor members (after a
/// `.`), nor its literals and scalar types, nor in a number literal (`1e-3`). A user error for
/// any other word of WGSL read so, and for the name of the function its code is the body of.
fn input_reads(code: &str) -> Result<Vec<(Range<usize>, &str)>> {
    let bytes = code.as_bytes();
    let mut reads = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        let starts_a_number = byte.is_ascii_digit()
            || (byte == b'.' && bytes.get(index + 1).is_some_and(u8::is_ascii_digit));
        if starts_a_number {
            index = number_end(bytes, index);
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
        let is_named_otherwise = before == Some('.') || matches!(after, Some('(' | '<'));
        if is_named_otherwise || LITERALS_AND_SCALAR_TYPES.contains(&name) {
            continue;
        }
        if name == EXPRESSION_OUTPUT {
            return Err(user_error!(
                "the expression reads '{name}', the name of the expression itself"
            )
            .fix("name the value otherwise"));
        }
        if is_wgsl_word(name) {
            return Err(
                user_error!("the expression reads '{name}', a word of WGSL").fix(format!(
                    "call it, `{name}(...)`, or name the value otherwise"
                )),
            );
        }
        reads.push((start..index, name));
    }
    Ok(reads)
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

/// The words of WGSL an expression reads without calling them: its literals, and the scalar types
/// a type's template names (`vec2<f32>`).
const LITERALS_AND_SCALAR_TYPES: &[&str] = &["true", "false", "bool", "f16", "f32", "i32", "u32"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_inputs_are_the_names_it_reads_once_each_in_order() {
        assert_eq!(input_names("b * sin(a) + b"), ["b", "a"]);
    }

    #[test]
    fn a_member_a_number_a_type_or_a_comment_is_no_input() {
        assert_eq!(
            input_names("vec2<f32>(p.x, 1.5e-3) + vec2f(0x1F, 2.) * .5 // half"),
            ["p"]
        );
    }

    #[test]
    fn a_word_of_wgsl_read_without_being_called_is_refused() {
        assert!(expression("length * 2.0").interface().is_err());
        assert!(expression("loop + 1.0").interface().is_err());
    }

    #[test]
    fn a_name_not_in_snake_case_is_refused() {
        assert!(expression("Speed * 2.0").interface().is_err());
    }

    #[test]
    fn its_pins_are_a_number_per_name_and_what_it_returns() {
        let declaration = ExpressionDeclaration::new("vec2f(a, b)", ValueType::Position2D);
        let interface = declaration.interface().unwrap();
        assert_eq!(interface.inputs.len(), 2);
        assert_eq!(interface.outputs.len(), 1);
    }

    #[test]
    fn a_comment_ends_with_its_line() {
        assert!(expression("a // half\n * 0.5").interface().is_ok());
    }

    fn expression(code: &str) -> ExpressionDeclaration {
        ExpressionDeclaration::new(code, ValueType::Number)
    }

    fn input_names(code: &str) -> Vec<String> {
        (expression(code).interface().unwrap().inputs.iter())
            .map(|input| input.contract.id.to_string())
            .collect()
    }
}
