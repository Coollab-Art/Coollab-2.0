//! A particle rule file (`.clbparticlerule`): a ```json5 block declaring the rule (its inputs,
//! custom attributes, categories and keywords), a ```wgsl block of its stage functions, and
//! optionally a ```md block documenting it, read as `declared_code` reads them.
//!
//! An input's type may name a ValueType without its dimension - `"Direction"`, `"Vector"` - which
//! each dimension reads as its own ValueType ([`value_type_in_dimension`]), its default written as
//! a 2D or a 3D value: a 2D one gets a z of 0 in 3D, a 3D one loses its z in 2D; a `"Direction"`
//! declares the `space` a 3D one is read in (`"World"`), which a 2D one ignores. `"Position"` and
//! `"Displacement"` are refused: no input holds one yet.
//!
//! What a WGSL type cannot say, a rule declares: the encoding its code reads each input of a
//! ValueType with a choice in (`slots::DeclaredEncoding`: a colour's `space` and `alpha`, an
//! angle's `unit`), and in its `attributes`, the encoding it reads and writes each such role in -
//! `{id: "color", space: "LinearSrgb", alpha: "Straight"}`, `{id: "rotation", unit: "Radians"}`,
//! which its system converts from and into the role's storage around each call
//! (`compiler::particles::role_encoding_in_rule`). Either is required: an undeclared one is
//! refused, naming it.

use crate::declared_code::{DeclaredCode, DeclaresEntry, read_declared_code};
use compiler::particles::{
    DeclaredAttribute, Dimension, Need, ParticleRuleSource, PerDimension, ReflectedRule,
    reflect_rule,
};
use scene_format::{EntryDeclaration, FileFormat, ReadBy, SceneId};
use serde::{Deserialize, Serialize};
use slots::prelude::FrequencyValue;
use slots::{
    DeclaredInput, Form, InputSlot, Interface, SlotId, SlotType, ValueType, declared_input_slots,
};
use std::num::NonZeroU32;
use std::path::Path;
use utils::{OptionExt, Result, ResultExt, unsupported_error, user_error, without_bom};

utils::hex_id!(
    /// Identifies a particle rule of a project: the id of the entry holding
    /// it, written the same, typed apart from a scene's so that placing a
    /// rule cannot be mistaken for calling a scene.
    RuleId,
    "rule"
);

impl RuleId {
    /// The rule the project's entry `entry` holds.
    pub const fn of_entry(entry: SceneId) -> Self {
        Self::from_raw(entry.raw())
    }

    /// The id of the project's entry holding it.
    pub const fn entry(self) -> SceneId {
        SceneId::from_raw(self.raw())
    }
}

#[derive(Clone, Debug)]
pub struct ParticleRuleFile {
    /// What its json5 block declares of it, its ```md block the description: what it does, for
    /// whoever places it.
    pub declaration: EntryDeclaration,
    pub source: ParticleRuleSource,
}

/// A particle rule file as a library entry holds it and a project copies it: its text, reading
/// no other file. A rule is no scene - it compiles only inside a particle scene - but an entry
/// like one, which a UiNode places.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema)]
pub struct ParticleRuleText {
    pub text: String,
}

impl ParticleRuleText {
    /// Read and reflected: slow-ish, naga validating its WGSL once per dimension.
    pub fn reflect(&self) -> Result<ReflectedRule> {
        reflect_rule(&read_particle_rule(&self.text)?.source)
    }

    /// Its [`rule_pins`] in the first dimension it compiles in, reflecting it: what a library
    /// lists of it, whatever the scene it is placed in.
    pub fn interface(&self) -> Result<Interface> {
        Ok(self.reflect_with_interface()?.1)
    }

    /// [`Self::reflect`] and [`Self::interface`], reflecting once.
    pub fn reflect_with_interface(&self) -> Result<(ReflectedRule, Interface)> {
        let rule = self.reflect()?;
        let interface = (rule.dimensions().next())
            .and_then(|dimension| rule_pins(&rule, dimension))
            .internal_context("a reflected rule compiles in no dimension")?;
        Ok((rule, interface))
    }
}

/// The pins of a UiNode placing `rule` in a particle scene of `dimension`: its inputs there, its
/// `drive_<role>` toggles among them; `None` where it does not compile.
pub fn rule_pins(rule: &ReflectedRule, dimension: Dimension) -> Option<Interface> {
    Some(Interface {
        inputs: rule.inputs(dimension)?.to_vec(),
        outputs: Vec::new(),
        functions: Vec::new(),
    })
}

impl FileFormat for ParticleRuleText {
    fn extensions() -> Vec<&'static str> {
        vec!["clbparticlerule"]
    }

    fn reads() -> Vec<(&'static str, ReadBy)> {
        Vec::new()
    }

    // TODO(Web) a file the user picked reaches a browser build as bytes, not a path.
    #[cfg_attr(
        target_arch = "wasm32",
        expect(
            clippy::disallowed_methods,
            reason = "reading from a path is the TODO(Web) above"
        )
    )]
    fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("could not read '{}'", path.display()))?;
        Ok(Self {
            text: without_bom(&text).to_owned(),
        })
    }

    fn declaration(&self) -> Result<EntryDeclaration> {
        Ok(read_particle_rule(&self.text)?.declaration)
    }
}

pub fn read_particle_rule(text: &str) -> Result<ParticleRuleFile> {
    let code = read_declared_code::<RuleDeclaration>(text)?;
    let entry_declaration = code.entry_declaration()?;
    let DeclaredCode {
        declaration, wgsl, ..
    } = code;
    let inputs = PerDimension {
        two: inputs_in(&declaration.inputs, Dimension::Two).context("in the json5 block")?,
        three: inputs_in(&declaration.inputs, Dimension::Three).context("in the json5 block")?,
    };
    Ok(ParticleRuleFile {
        declaration: entry_declaration,
        source: ParticleRuleSource {
            wgsl,
            inputs,
            attributes: declaration.attributes,
            multiply: declaration.multiply,
            add: declaration.add,
            hard: declaration.hard,
            min_rate: declaration.min_rate_hz,
            needs: declaration.needs,
            iterations: declaration.iterations,
        },
    })
}

/// The inputs `declared` declares, as `dimension` reads them. Its errors name the input, not its
/// line: the json5 block is read into values first, to resolve the ValueTypes without a dimension.
// TODO(Particles) Keep each input's span (a json5 parser reporting positions) and attach its file
// line to its errors again, as the rest of a rule file's diagnostics do.
fn inputs_in(declared: &[serde_json::Value], dimension: Dimension) -> Result<Vec<InputSlot>> {
    let mut inputs = Vec::new();
    for (index, input) in declared.iter().enumerate() {
        let named = || match input.get("id").and_then(serde_json::Value::as_str) {
            Some(id) => format!("in input `{id}`"),
            None => format!("in input number {}", index + 1),
        };
        let input = resolved_in(input, dimension).with_context(named)?;
        let input: DeclaredInput = serde_json::from_value(input).with_context(named)?;
        inputs.push(input);
    }
    let inputs = declared_input_slots(&inputs)?;
    for input in &inputs {
        let slot_type = input.contract.slot_type();
        let is_read = match &slot_type {
            SlotType::Leaf(leaf) => {
                *leaf.form() == Form::Value
                    || (leaf.is_image() && *leaf.value_type() == ValueType::Color)
            }
            SlotType::Bundle { .. } => false,
        };
        if !is_read {
            return Err(unsupported_error!(
                "a particle rule's input `{}` of type {slot_type}",
                input.contract.id
            )
            .fix("declare it a single value, or an image of colours"));
        }
    }
    Ok(inputs)
}

/// `input` with its type's ValueType, if it names one without its dimension, the ValueType of
/// `dimension`, and its default, a 2D or a 3D value, as many components long.
fn resolved_in(input: &serde_json::Value, dimension: Dimension) -> Result<serde_json::Value> {
    let mut input = input.clone();
    let Some(family) = input
        .pointer("/type/value_type")
        .and_then(serde_json::Value::as_str)
    else {
        return Ok(input);
    };
    let family = family.to_owned();
    let Some(value_type) = value_type_in_dimension(&family, dimension)? else {
        return Ok(input);
    };
    if let Some(declared_value_type) = input.pointer_mut("/type/value_type") {
        *declared_value_type =
            serde_json::to_value(value_type).internal_context("naming a ValueType")?;
    }
    // A 3D direction's frame, which a 2D one has not.
    if value_type == ValueType::Direction2D
        && let Some(declaration) = input.as_object_mut()
    {
        declaration.remove("space");
    }
    if let Some(serde_json::Value::Array(components)) = input.pointer_mut("/default") {
        if !matches!(components.len(), 2 | 3) {
            return Err(
                user_error!("a `{family}` default of {} components", components.len())
                    .fix("write it as a 2D or a 3D value"),
            );
        }
        let length = match dimension {
            Dimension::Two => 2,
            Dimension::Three => 3,
        };
        components.resize(length, serde_json::Value::from(0.0));
    }
    Ok(input)
}

/// The ValueType `family`, a ValueType named without its dimension, is in `dimension`: `None` for
/// a name that is no family.
fn value_type_in_dimension(family: &str, dimension: Dimension) -> Result<Option<ValueType>> {
    let (two, three) = match family {
        "Direction" => (ValueType::Direction2D, ValueType::Direction3D),
        "Vector" => (ValueType::Vector2, ValueType::Vector3),
        // TODO(Slots) Accepted once a position and a displacement have a value an input holds,
        // which waits for the unit of the space particles live in.
        "Position" | "Displacement" => {
            return Err(
                unsupported_error!("a `{family}` input: no input holds one yet")
                    .fix("declare it a `Vector` or a `Direction`"),
            );
        }
        _ => return Ok(None),
    };
    Ok(Some(match dimension {
        Dimension::Two => two,
        Dimension::Three => three,
    }))
}

/// The json5 block. Unknown keys are refused, so a misspelt key errors rather than being ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleDeclaration {
    /// Its [`EntryDeclaration::id`].
    #[serde(default)]
    id: Option<String>,
    /// Its [`EntryDeclaration::name`].
    #[serde(default)]
    name: Option<String>,
    /// Its [`EntryMetadata::categories`].
    #[serde(default)]
    categories: Vec<String>,
    /// Its [`EntryMetadata::keywords`].
    #[serde(default)]
    keywords: Vec<String>,
    /// Each a [`DeclaredInput`] once its dimension is resolved ([`resolved_in`]).
    #[serde(default)]
    inputs: Vec<serde_json::Value>,
    /// Its custom attributes, and the encoding it reads and writes each role of a ValueType with a
    /// choice in (`DeclaredAttribute`).
    #[serde(default)]
    attributes: Vec<DeclaredAttribute>,
    /// The attributes its writes multiply rather than set.
    #[serde(default)]
    multiply: Vec<SlotId>,
    /// The attributes its writes add to rather than set.
    #[serde(default)]
    add: Vec<SlotId>,
    /// Whether its `constrain` must hold at the end of a tick (a wrap, a bound).
    #[serde(default)]
    hard: bool,
    /// The rate below which it misbehaves, in steps per second.
    #[serde(default)]
    min_rate_hz: Option<FrequencyValue>,
    /// What it reads besides its own particle: `[{neighbors: {reach: {radius: "<input id>"}}}]`,
    /// or `[{neighbors: {reach: "touching"}}]`.
    #[serde(default)]
    needs: Vec<Need>,
    /// How many times a step runs the constraints, for a rule whose physics converges over
    /// several passes: `iterations: 4`.
    #[serde(default)]
    iterations: Option<NonZeroU32>,
}

impl DeclaresEntry for RuleDeclaration {
    fn id(&self) -> Option<&str> {
        self.id.as_deref()
    }

    fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    fn categories(&self) -> &[String] {
        &self.categories
    }

    fn keywords(&self) -> &[String] {
        &self.keywords
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::particles::{Field, NeighborReach, StageKind, reflect_rule};

    const WANDER: &str = r#"
```md
Pushes each particle along a direction that turns over time.
```

```json5
{
    inputs: [
        {id: "strength", type: {value_type: "Number"}, default: 0.5},
    ],
    attributes: [{id: "phase"}],
    categories: ["Motion"],
    keywords: ["drift"],
}
```

```wgsl
struct InitOut { phase: f32 }
fn init() -> InitOut { return InitOut(0.0); }

struct ForceIn { phase: f32 }
struct ForceOut { force: Vec, phase: f32 }
fn force(p: ForceIn) -> ForceOut {
    return ForceOut(Vec(strength() * cos(p.phase)), p.phase + 0.1);
}
```
"#;

    #[test]
    fn a_rule_file_reads_into_a_reflectable_source() {
        let file = read_particle_rule(WANDER).unwrap();
        assert!(file.declaration.metadata.categories.iter().eq(["Motion"]));
        assert!(file.declaration.metadata.keywords.iter().eq(["drift"]));
        assert!(
            file.declaration
                .metadata
                .description
                .unwrap()
                .contains("turns over time")
        );
        let rule = reflect_rule(&file.source).unwrap();
        let force = rule.stage(StageKind::Force).unwrap();
        assert!(
            force
                .output
                .as_ref()
                .unwrap()
                .fields
                .contains(&Field::Force)
        );
    }

    /// A ValueType named without its dimension is each dimension's own, its default as long.
    #[test]
    fn a_dimension_free_value_type_follows_the_dimension() {
        let text = WANDER.replace(
            r#"{id: "strength", type: {value_type: "Number"}, default: 0.5},"#,
            r#"{id: "strength", type: {value_type: "Number"}, default: 0.5},
        {id: "toward", type: {value_type: "Direction"}, default: [0, -1], space: "World"},"#,
        );
        let rule = reflect_rule(&read_particle_rule(&text).unwrap().source).unwrap();
        let toward = |dimension| rule.inputs(dimension).unwrap()[1].clone();
        let (flat, deep) = (toward(Dimension::Two), toward(Dimension::Three));
        assert_eq!(
            flat.contract.slot_type().single_value_type(),
            Some(&ValueType::Direction2D)
        );
        assert_eq!(
            deep.contract.slot_type().single_value_type(),
            Some(&ValueType::Direction3D)
        );
        let components = |input: &InputSlot| {
            input
                .default
                .as_ref()
                .unwrap()
                .float_components()
                .unwrap()
                .len()
        };
        assert_eq!((components(&flat), components(&deep)), (2, 3));
    }

    const TINT: &str = r#"
```json5
{
    inputs: [
        {id: "tint", type: {value_type: "Color", with_alpha: true}, default: {r: 1, g: 0.5, b: 0, a: 1}, space: "LinearSrgb", alpha: "Straight"},
    ],
    attributes: [{id: "color", space: "LinearSrgb", alpha: "Straight"}],
}
```

```wgsl
struct InitOut { color: vec4<f32> }
fn init() -> InitOut { return InitOut(tint()); }
```
"#;

    /// A colour, an input or the role, declares the space and alpha its code reads it in: an
    /// undeclared one is refused, naming it.
    #[test]
    fn a_colour_declares_its_encoding() {
        assert!(ParticleRuleText::reflect(&text(TINT)).is_ok());
        let undeclared_role = TINT.replace(
            r#"attributes: [{id: "color", space: "LinearSrgb", alpha: "Straight"}],"#,
            "",
        );
        let error = text(&undeclared_role).reflect().unwrap_err().to_string();
        assert!(error.contains("`color`"), "{error}");
        let undeclared_input = TINT.replace(r#", space: "LinearSrgb", alpha: "Straight"},"#, "},");
        let error = read_particle_rule(&undeclared_input)
            .unwrap_err()
            .to_string();
        assert!(error.contains("`tint`"), "{error}");
    }

    /// A direction's frame is a 3D one's: a 2D rule reads the direction alone.
    #[test]
    fn a_direction_declares_its_frame_for_3d() {
        let toward = serde_json::json!(
            {"id": "toward", "type": {"value_type": "Direction"}, "default": [0, -1], "space": "World"}
        );
        assert!(inputs_in(std::slice::from_ref(&toward), Dimension::Two).is_ok());
        assert!(inputs_in(&[toward], Dimension::Three).is_ok());
        let unframed = serde_json::json!(
            {"id": "toward", "type": {"value_type": "Direction"}, "default": [0, -1]}
        );
        assert!(inputs_in(&[unframed], Dimension::Three).is_err());
    }

    fn text(text: &str) -> ParticleRuleText {
        ParticleRuleText {
            text: text.to_owned(),
        }
    }

    /// A rule samples an image of colours, and reads no other function.
    #[test]
    fn a_shape_input_is_refused() {
        let shape = serde_json::json!({"id": "shape", "type": {
            "value_type": "SignedDistance",
            "parameters": [{"id": "position", "type": "Position2D"}]
        }});
        assert!(inputs_in(&[shape], Dimension::Two).is_err());
    }

    #[test]
    fn a_position_input_is_refused_until_one_holds_a_value() {
        let center = serde_json::json!({"id": "center", "type": {"value_type": "Position"}});
        assert!(inputs_in(&[center], Dimension::Two).is_err());
    }

    /// Neither a 2D nor a 3D value: refused rather than resized.
    #[test]
    fn a_dimension_free_default_of_another_length_is_refused() {
        let toward = serde_json::json!(
            {"id": "toward", "type": {"value_type": "Direction"}, "default": [0, 0, 0, 1]}
        );
        assert!(inputs_in(&[toward], Dimension::Two).is_err());
    }

    #[test]
    fn write_modes_and_hard_are_read_from_the_json5_block() {
        let text = WANDER.replace(
            "attributes: [{id: \"phase\"}],",
            "attributes: [{id: \"phase\"}], add: [\"phase\"], hard: false,",
        );
        let file = read_particle_rule(&text).unwrap();
        assert_eq!(file.source.add.len(), 1);
        assert!(!file.source.hard);
    }

    /// A unit variant of a reach is a string in json5; zero iterations are refused.
    #[test]
    fn touching_neighbors_and_iterations_are_read_from_the_json5_block() {
        let text = WANDER.replace(
            "attributes: [{id: \"phase\"}],",
            "attributes: [{id: \"phase\"}], needs: [{neighbors: {reach: \"touching\"}}], iterations: 4,",
        );
        let file = read_particle_rule(&text).unwrap();
        assert_eq!(
            file.source.needs,
            [Need::Neighbors {
                reach: NeighborReach::Touching
            }]
        );
        assert_eq!(file.source.iterations, NonZeroU32::new(4));
        assert!(read_particle_rule(&text.replace("iterations: 4", "iterations: 0")).is_err());
    }

    #[test]
    fn an_unknown_json5_key_is_refused() {
        let text = WANDER.replace("attributes:", "atributes:");
        assert!(read_particle_rule(&text).is_err());
    }

    #[test]
    fn a_wgsl_error_names_its_line_in_the_file() {
        let text = WANDER.replace("p.phase + 0.1", "p.phase + undeclared");
        let file = read_particle_rule(&text).unwrap();
        let message = reflect_rule(&file.source).unwrap_err().to_string();
        let line = WANDER
            .lines()
            .position(|line| line.contains("p.phase + 0.1"))
            .unwrap()
            + 1;
        assert!(message.contains(&format!(":{line}:")), "{message}");
    }
}
