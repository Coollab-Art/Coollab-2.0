//! The WGSL appended after a rule's own text, so its lines stay the file's: one argumentless
//! function per value input, named like it. A function input - and a value input a function is
//! lifted into - is called like it too, its function composed by the kernel (`RuleFunction`), or
//! a placeholder where nothing calls it. What it calls besides them it imports
//! (`coollab::random`, `coollab::dimension`), or the kernel declares (`rule_prelude_wgsl`).

use crate::FRAME_WGSL;
use crate::gpu_helpers::{conversions_wgsl, footprint_wgsl};
use crate::ir::ValueFunctionType;
use crate::parse_wgsl::parse_wgsl_we_wrote;
use crate::uniform_field::wgsl_type_of_code;
use runtime::UiNodePath;
use runtime::gpu::encoding_conversion::EncodingConversion;
use slots::prelude::{AngleValue, FrequencyValue, Rotation2DValue, Value};
use slots::{Dimension, Encoding, Form, InputSlot, SlotType, ValueType};
use std::sync::LazyLock;
use utils::{
    OptionExt, Result, ResultExt, internal_error, stable_hash, unsupported_error, user_error,
};

/// The WGSL a kernel seeds each stage's random state with (`random_seed_wgsl`): `random_mix`,
/// pcg4d (Jarzynski and Olano, Hash Functions for GPU Rendering, 2020), so every input moves
/// every bit of the stream's first state. A rule draws from the state through the modules it
/// imports (`coollab::random`), which only need a state to start from: nothing needs their hashes
/// to agree with it. See `280-Particle Random Draws.md`.
pub(super) fn random_mix_wgsl() -> &'static str {
    r"fn random_mix(element_id: u32, stream: u32, step: u32, placement: u32) -> u32 {
    var mixed = vec4<u32>(element_id, stream, step, placement) * 1664525u + 1013904223u;
    mixed.x += mixed.y * mixed.w;
    mixed.y += mixed.z * mixed.x;
    mixed.z += mixed.x * mixed.y;
    mixed.w += mixed.y * mixed.z;
    mixed ^= mixed >> vec4<u32>(16u);
    mixed.x += mixed.y * mixed.w;
    mixed.y += mixed.z * mixed.x;
    mixed.z += mixed.x * mixed.y;
    mixed.w += mixed.y * mixed.z;
    return mixed.x ^ mixed.y ^ mixed.z ^ mixed.w;
}
"
}

/// What a rule's text is reflected with, after its inputs' functions: what a kernel declares
/// besides its bindings - `random_mix`, the footprint (`footprint()`, one pixel of the reference
/// frame: no kernel sets it, so every invocation evaluates at the same scale), and what a
/// ValueFunction composed into it calls, the conversions between encodings, `luminance(rgb)`,
/// the luminance of a linear colour, Rec. 709's, as the runtime reads it, and the frame's
/// functions (`FRAME_WGSL`) - so a rule naming something of its own like one of them is refused
/// where it wrote it.
pub(super) fn rule_prelude_wgsl() -> &'static str {
    static WGSL: LazyLock<String> = LazyLock::new(|| {
        format!(
            "{}{}{}{}",
            random_mix_wgsl(),
            footprint_wgsl(),
            conversions_wgsl(),
            FRAME_WGSL
        )
    });
    &WGSL
}

/// The names [`rule_prelude_wgsl`] declares - its functions, their helpers', its globals and its
/// constants - read off it once: what no input of a rule may be named.
pub(super) fn built_in_names() -> Result<&'static [String]> {
    static NAMES: LazyLock<Result<Vec<String>>> = LazyLock::new(|| {
        let module = parse_wgsl_we_wrote(rule_prelude_wgsl(), "the rule prelude")?;
        let functions = (module.functions.iter()).filter_map(|(_, function)| function.name.clone());
        let globals =
            (module.global_variables.iter()).filter_map(|(_, global)| global.name.clone());
        let constants = (module.constants.iter()).filter_map(|(_, constant)| constant.name.clone());
        Ok(functions.chain(globals).chain(constants).collect())
    });
    NAMES.as_deref().map_err(Clone::clone)
}

/// The statement an entry point runs before it calls the output `output` of the rule placed by
/// `rule`, when it takes a random state: `variable` declared, the state seeded from `seed`'s
/// expressions, which the call is given a pointer to. See `316-Simulation Roles.md`.
pub(super) fn random_seed_wgsl(
    rule: &UiNodePath,
    output: &str,
    variable: &str,
    seed: &RandomSeed,
) -> String {
    format!(
        "    var {variable} = random_mix({}, {}u, {}, {});\n",
        seed.element_id,
        random_stream(rule, output),
        seed.step,
        seed.placement
    )
}

/// What seeds a stage's random stream besides its rule and the stage, each a WGSL expression: its
/// particle's `element_id`, the step index, and the placement of the particle scene (`placement`:
/// two placements of one scene compile into one function, which tells them apart by this value
/// only).
pub(super) struct RandomSeed {
    pub element_id: String,
    pub step: String,
    pub placement: String,
}

/// What tells the random stream of the output `output` of the rule placed by `rule` apart from
/// every other output's, so two instances of one rule, and two outputs of one, draw apart. Stable
/// across runs and versions: an export draws as the last one did. Two placements of one scene
/// inlined into one system are two sets of members, which draw apart too.
fn random_stream(rule: &UiNodePath, output: &str) -> u32 {
    let hash = stable_hash(&format!("{rule}/{output}"));
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the high half is mixed into the low one first"
    )]
    let folded = (hash ^ (hash >> 32)) as u32;
    folded
}

/// What a rule's run-time input is, which says how its code reads it and how a kernel binds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RuleInputKind {
    /// A value with a default, which its code reads through a function named like it: a field
    /// of the kernel's `parameters` uniform, or the function wired into it, lifted.
    Value,
    /// A function - of a position, an image - with no default, which its code calls (`image(q)`):
    /// composed into the kernel, or read from what it is baked into (`RuleFunction`).
    Function,
}

impl RuleInputKind {
    pub fn of(input: &InputSlot) -> Self {
        match input.contract.slot_type() {
            SlotType::Leaf(leaf) if *leaf.form() != Form::Value => Self::Function,
            _ => Self::Value,
        }
    }
}

/// The type rule code calls `input` as, a function of `form`'s parameters - a function input's
/// own (`declared_form`), or those of the function lifted into a value input: what it reads the
/// value as.
pub(crate) fn called_type(input: &InputSlot, form: Form) -> Result<ValueFunctionType> {
    Ok(ValueFunctionType {
        encoding: called_encoding(input)?.into(),
        form,
    })
}

/// The form `input`, a function input, declares.
pub(crate) fn declared_form(input: &InputSlot) -> Result<Form> {
    let id = &input.contract.id;
    let leaf = (input.contract.leaf())
        .with_internal_context(|| format!("the function input `{id}` is a Bundle"))?;
    Ok(leaf.slot_type.form().clone())
}

/// The encoding `input`'s code reads it in: for a ValueType with an encoding choice, the one it
/// declares (`read_encoding`), else its ValueType's own.
fn called_encoding(input: &InputSlot) -> Result<Encoding> {
    let id = &input.contract.id;
    let leaf = (input.contract.leaf())
        .with_internal_context(|| format!("the input `{id}` is a Bundle"))?;
    let value_type = *leaf.slot_type.value_type();
    if value_type.has_encoding_choice() {
        return read_encoding(input);
    }
    Encoding::of_shader_value(value_type)
        .with_internal_context(|| format!("the input `{id}`, of a {value_type:?} no shader holds"))
}

/// A function input's function as reflection compiles it, and as a kernel calling no stage that
/// reads it declares it: never called.
fn unbound_function_wgsl(input: &InputSlot) -> Result<String> {
    let function = called_type(input, declared_form(input)?)?;
    let zero = format!("{}()", wgsl_type_of_code(&function.encoding)?);
    function.wgsl_function_returning(input.contract.id.as_str(), &zero)
}

/// How a kernel reads an input of a rule it composes.
#[derive(PartialEq, Eq)]
pub(super) enum SlotBinding {
    /// Through a field of the `parameters` uniform, named so.
    Uniform(String),
    /// Not at all: no stage the kernel calls reads it.
    Unread,
    /// Through the function wired into it, which the kernel composes and binds to its name
    /// (`RuleFunction`).
    Composed,
}

/// The functions of each input: a value's returning its default; a function input's a
/// placeholder never called: what reflection compiles a rule with. A kernel reads what it binds
/// instead (`slot_bound_functions_wgsl`).
pub(super) fn slot_functions_wgsl(inputs: &[InputSlot], dimension: Dimension) -> Result<String> {
    let mut wgsl = String::new();
    for input in inputs {
        let id = &input.contract.id;
        if RuleInputKind::of(input) == RuleInputKind::Function {
            wgsl += &unbound_function_wgsl(input)?;
            wgsl += "\n";
            continue;
        }
        let (ty, literal) = default_literal(input, dimension)?;
        wgsl += &format!("fn {id}() -> {ty} {{ return {literal}; }}\n");
    }
    Ok(wgsl)
}

/// The functions of each input, reading what the kernel binds of it as `binding` says - a value's
/// field of the `parameters` uniform - or as reflection compiles them, for an input no stage the
/// kernel calls reads, which the kernel binds nothing of; nothing for an input whose function the
/// kernel composes.
/// A Bool and an Event are stored as a `u32`, which a uniform can hold. An Event reads whether it
/// fired in this step: in a frame cut into substeps, the first only, which its call gives an
/// untriggered event in the others (`OpCall`).
pub(super) fn slot_bound_functions_wgsl(
    inputs: &[&InputSlot],
    dimension: Dimension,
    binding: impl Fn(&InputSlot) -> SlotBinding,
) -> Result<String> {
    let mut wgsl = String::new();
    for input in inputs {
        let id = &input.contract.id;
        let binding = binding(input);
        if binding == SlotBinding::Composed {
            continue;
        }
        if RuleInputKind::of(input) == RuleInputKind::Function {
            wgsl += &unbound_function_wgsl(input)?;
            wgsl += "\n";
            continue;
        }
        let (ty, literal) = default_literal(input, dimension)?;
        let read = match (binding, ty) {
            (SlotBinding::Unread | SlotBinding::Composed, _) => literal,
            (SlotBinding::Uniform(field), "bool") => format!("parameters.{field} != 0u"),
            (SlotBinding::Uniform(field), _) => format!("parameters.{field}"),
        };
        wgsl += &format!("fn {id}() -> {ty} {{ return {read}; }}\n");
    }
    Ok(wgsl)
}

/// The WGSL type a uniform field holding `input` is declared as.
pub(super) fn uniform_parameter_wgsl_type(
    input: &InputSlot,
    dimension: Dimension,
) -> Result<&'static str> {
    let (ty, _) = default_literal(input, dimension)?;
    Ok(match ty {
        "bool" => "u32",
        ty => ty,
    })
}

/// The ValueType a uniform field holding `input` takes and what it stores, when its WGSL type
/// alone does not say it: a Bool's and an Event's `u32`, a Percentage's, an Opacity's or a
/// Frequency's `f32`, an Enum's option as its number in a `u32`; for a ValueType with an encoding
/// choice, the encoding the rule declares its code reads it in (a colour's space and alpha, an
/// angle's unit), which the uniform write converts a value into (`write_encoded_bytes`) - each
/// value's ValueType, which a pin typed by the WGSL type alone (a `u32`'s Integer, an `f32`'s
/// Number) would refuse.
pub(super) fn parameter_stored_as(
    input: &InputSlot,
    dimension: Dimension,
) -> Result<Option<(ValueType, Encoding)>> {
    let id = &input.contract.id;
    let default = (input.fields(dimension).default.as_ref())
        .with_internal_context(|| format!("the input `{id}` has no default"))?;
    let encoding = match default {
        Value::Bool(_) => Encoding::Bool,
        Value::Event(_) => Encoding::Event,
        Value::Percentage(_) => Encoding::Percentage,
        Value::Opacity(_) => Encoding::Opacity,
        Value::Frequency(_) => Encoding::Frequency,
        Value::Length(_) => Encoding::Length,
        Value::Enum(_) => Encoding::Integer,
        _ if default.value_type().has_encoding_choice() => read_encoding(input)?,
        _ => return Ok(None),
    };
    Ok(Some((default.value_type(), encoding)))
}

/// The encoding `input`'s code reads it in: the one its declaration has it accept
/// (`slots::DeclaredEncoding`), which a value is converted into on its way, by the uniform write.
fn read_encoding(input: &InputSlot) -> Result<Encoding> {
    let id = &input.contract.id;
    let listed = (input.contract.leaf())
        .and_then(|leaf| leaf.encodings.listed(leaf.slot_type.value_type()))
        .unwrap_or_default();
    match listed[..] {
        [read_as] => Ok(read_as),
        _ => Err(internal_error!(
            "the input `{id}` accepts {listed:?}, not the one encoding its code reads it in"
        )),
    }
}

/// The WGSL type `input`'s code reads it as, and a literal of its default in the encoding it
/// reads it in.
fn default_literal(input: &InputSlot, dimension: Dimension) -> Result<(&'static str, String)> {
    let id = &input.contract.id;
    let default = (input.fields(dimension).default.as_ref())
        .with_internal_context(|| format!("the input `{id}` has no default"))?;
    let read_as = if default.value_type().has_encoding_choice() {
        Some(read_encoding(input)?)
    } else {
        None
    };
    typed_literal(default, read_as).with_context(|| format!("in input `{id}`"))
}

/// `value` as a WGSL type and a literal of it, in `read_as` for a ValueType with an encoding
/// choice: a colour in its space and alpha, an angle in its unit, a duration in seconds.
fn typed_literal(value: &Value, read_as: Option<Encoding>) -> Result<(&'static str, String)> {
    let float = |value: f64| -> Result<String> {
        let narrowed = value as f32;
        if narrowed.is_finite() {
            Ok(format!("{narrowed:?}f"))
        } else {
            Err(user_error!(
                "its default {value} does not fit in a 32-bit float"
            ))
        }
    };
    let vector = |components: &[f64]| -> Result<String> {
        let components = (components.iter())
            .map(|component| float(*component))
            .collect::<Result<Vec<_>>>()?;
        Ok(format!(
            "vec{}<f32>({})",
            components.len(),
            components.join(", ")
        ))
    };
    // A value of a ValueType with an encoding choice, in the one its code reads it in.
    let read_in = |components: &[f64]| -> Result<[f64; 4]> {
        let value_type = value.value_type();
        let read_as =
            read_as.with_internal_context(|| format!("a {value_type:?} read in no encoding"))?;
        let held = Encoding::of_cpu_value(value_type)
            .with_internal_context(|| format!("no value holds a {value_type:?}"))?;
        EncodingConversion::between(&held, &read_as)?.applied_to(components)
    };
    Ok(match value {
        Value::Number(number) => ("f32", float(number.0)?),
        Value::Percentage(number) => ("f32", float(number.0)?),
        Value::Opacity(number) => ("f32", float(number.0)?),
        // In the one unit of its dimension (`slots`'s `frame.rs`).
        Value::Length(length) => ("f32", float(length.0)?),
        Value::Integer(integer) => {
            let narrowed = i32::try_from(integer.0)
                .with_context(|| format!("its default {} does not fit in 32 bits", integer.0))?;
            ("i32", format!("{narrowed}i"))
        }
        Value::Bool(boolean) => ("bool", boolean.0.to_string()),
        // Its default: untriggered.
        Value::Event(event) => ("bool", event.triggered().to_string()),
        // A position, a direction, a displacement, a quaternion: a vector a shader holds as it is.
        Value::Vector2(_)
        | Value::Position2D(_)
        | Value::Displacement2D(_)
        | Value::Direction2D(_)
        | Value::Vector3(_)
        | Value::Position3D(_)
        | Value::Displacement3D(_)
        | Value::Direction3D(_)
        | Value::Rotation3D(_)
        | Value::Vector4(_) => {
            let components = (value.float_components()).with_internal_context(|| {
                format!("a {:?} has no components", value.value_type())
            })?;
            let ty = match components.len() {
                2 => "vec2<f32>",
                3 => "vec3<f32>",
                _ => "vec4<f32>",
            };
            (ty, vector(components)?)
        }
        Value::Color(color) => (
            "vec4<f32>",
            vector(&read_in(&color.channels().map(f64::from))?)?,
        ),
        Value::Angle(AngleValue(radians)) | Value::Rotation2D(Rotation2DValue(radians)) => {
            ("f32", float(read_in(&[*radians])?[0])?)
        }
        Value::Duration(duration) => ("f32", float(duration.in_seconds_f64())?),
        Value::Frequency(FrequencyValue(hertz)) => ("f32", float(*hertz)?),
        Value::Enum(option) => {
            let index = (option.as_int())
                .and_then(|index| u32::try_from(index).ok())
                .with_internal_context(|| format!("the Enum value {option:?} has no index"))?;
            ("u32", format!("{index}u"))
        }
        value => {
            return Err(unsupported_error!(
                "a particle rule input of kind {:?}",
                value.value_type()
            ));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::{Dimension, ui_node_path};
    use slots::prelude::{IntegerValue, NumberValue, Vector2Value};
    use slots::{
        AngleUnit, Carrier, ColorSpace, ColorSpaceId, DeclaredInput, declared_input_slots,
    };

    #[test]
    fn two_instances_and_two_outputs_draw_from_streams_apart() {
        let (one, two) = (ui_node_path(0, 1), ui_node_path(0, 2));
        assert_ne!(random_stream(&one, "init"), random_stream(&two, "init"));
        assert_ne!(random_stream(&one, "init"), random_stream(&one, "evolve"));
    }

    /// Pinned: the same project must draw the same particles in every version.
    #[test]
    fn a_random_stream_is_stable() {
        assert_eq!(
            random_stream(&ui_node_path(0x1f, 3), "spawn"),
            3_907_671_384
        );
    }

    #[test]
    fn a_default_too_big_for_its_gpu_type_is_refused() {
        assert!(typed_literal(&Value::Number(NumberValue(1e40)), None).is_err());
        assert!(typed_literal(&Value::Integer(IntegerValue(i64::MAX)), None).is_err());
    }

    fn declared(json: &str) -> InputSlot {
        let declared: Vec<DeclaredInput> = serde_json::from_str(&format!("[{json}]")).unwrap();
        let input = declared_input_slots(&declared, Carrier::Data, &|_| Ok(None))
            .unwrap()
            .remove(0);
        input.in_dimension(Dimension::Two).unwrap()
    }

    fn first_float(literal: &str) -> f32 {
        let start = literal.find('(').map_or(0, |open| open + 1);
        let number: String = (literal[start..].chars())
            .take_while(|character| character.is_ascii_digit() || matches!(character, '.' | '-'))
            .collect();
        number.parse().unwrap()
    }

    /// A rule reads a colour in the space it declares: sRGB 0.5 reaches a linear one as about
    /// 0.214, in its uniform field as in its default.
    #[test]
    fn a_colour_input_reaches_its_code_in_its_declared_space() {
        let tint = declared(
            r#"{"id": "tint", "type": {"value_type": "Color", "with_alpha": true}, "default": {"r": 0.5, "g": 0.5, "b": 0.5, "a": 1}, "space": "linear_srgb", "alpha": "Straight"}"#,
        );
        let (_, stored) = parameter_stored_as(&tint, Dimension::Two).unwrap().unwrap();
        assert_eq!(
            stored.color_space().map(ColorSpace::id),
            Some(ColorSpaceId::LinearSrgb)
        );
        let (_, literal) = default_literal(&tint, Dimension::Two).unwrap();
        assert!((first_float(&literal) - 0.214).abs() < 1e-3, "{literal}");
    }

    /// An angle is held in radians; a rule declaring degrees reads it in degrees.
    #[test]
    fn an_angle_input_reaches_its_code_in_its_declared_unit() {
        let turn = declared(
            r#"{"id": "turn", "type": {"value_type": "Angle"}, "default": 3.141592653589793, "unit": "Degrees"}"#,
        );
        assert_eq!(
            parameter_stored_as(&turn, Dimension::Two).unwrap(),
            Some((
                ValueType::Angle,
                Encoding::Angle {
                    unit: AngleUnit::Degrees
                }
            ))
        );
        let (ty, literal) = default_literal(&turn, Dimension::Two).unwrap();
        assert_eq!(ty, "f32");
        assert!((first_float(&literal) - 180.).abs() < 1e-3, "{literal}");
    }

    #[test]
    fn a_vector_default_is_one_literal_per_component() {
        let (ty, literal) = typed_literal(
            &Value::Vector2(Vector2Value(glam::DVec2::new(0.5, -1.0))),
            None,
        )
        .unwrap();
        assert_eq!(ty, "vec2<f32>");
        assert!(naga::front::wgsl::parse_str(&format!("const c: {ty} = {literal};")).is_ok());
    }
}
