//! A particle rule file (`.clbparticlerule`): a ```json5 block declaring the rule (its inputs
//! and custom attributes), a ```wgsl block of its stage functions, and optionally a ```md block
//! documenting it (`utils::DOC_BLOCK_LANGUAGE`), nothing outside them. Each block is parsed on
//! its file's lines, so the errors of json5 and naga name the file's.
//!
//! An input's type may name a kind without its dimension - `"Position"`, `"Direction"`,
//! `"Vector"`, `"Displacement"` - which each dimension reads as its own kind
//! ([`kind_in_dimension`]), its default written as a 2D or a 3D value: a 2D one gets a z of 0
//! in 3D, a 3D one loses its z in 2D. Only a direction and a vector are values an input holds yet:
//! a position and a displacement wait for the unit of the space particles live in.

use compiler::particles::{
    DeclaredAttribute, Dimension, ParticleRuleSource, PerDimension, ReflectedRule, reflect_rule,
};
use scene_format::{FileFormat, ReadBy, SceneId};
use serde::{Deserialize, Serialize};
use slots::prelude::FrequencyValue;
use slots::{DeclaredInput, InputSlot, Interface, SlotId, TypeKind, declared_input_slots};
use std::path::Path;
use utils::{
    OptionExt, Result, ResultExt, doc_block, parse_code_file, unsupported_error, without_bom,
};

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
    /// Its ```md block, markdown: what the nodes menu shows of it.
    pub doc: Option<String>,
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

    /// Its ```md block, markdown, read without reading the rest of it.
    pub fn doc(&self) -> Result<Option<&str>> {
        Ok(doc_block(&self.text)?.map(|block| block.code))
    }

    /// Its [`rule_pins`] in the first dimension it compiles in, reflecting it: what a library
    /// lists of it, whatever the scene it is placed in.
    pub fn interface(&self) -> Result<Interface> {
        let rule = self.reflect()?;
        rule.dimensions()
            .next()
            .and_then(|dimension| rule_pins(&rule, dimension))
            .internal_context("a reflected rule compiles in no dimension")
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
}

pub fn read_particle_rule(text: &str) -> Result<ParticleRuleFile> {
    let file = parse_code_file(text, ["json5", "wgsl"])?;
    let [json5_block, wgsl_block] = file.blocks;
    let declaration: RuleDeclaration = json5::from_str(&json5_block.code_on_its_file_lines())
        .context("reading the json5 block")?;
    let inputs = PerDimension {
        two: inputs_in(&declaration.inputs, Dimension::Two).context("in the json5 block")?,
        three: inputs_in(&declaration.inputs, Dimension::Three).context("in the json5 block")?,
    };
    Ok(ParticleRuleFile {
        doc: file.doc.map(|block| block.code.to_owned()),
        source: ParticleRuleSource {
            wgsl: wgsl_block.code_on_its_file_lines(),
            inputs,
            attributes: declaration.attributes,
            multiply: declaration.multiply,
            add: declaration.add,
            hard: declaration.hard,
            min_rate: declaration.min_rate_hz,
        },
    })
}

/// The inputs `declared` declares, as `dimension` reads them; the inner error when one names a
/// kind without its dimension that `dimension` has none of.
fn inputs_in(
    declared: &[serde_json::Value],
    dimension: Dimension,
) -> Result<Result<Vec<InputSlot>>> {
    let mut inputs = Vec::new();
    for (index, input) in declared.iter().enumerate() {
        let input = match resolved_in(input, dimension) {
            Ok(input) => input,
            Err(error) => return Ok(Err(error)),
        };
        let input: DeclaredInput = serde_json::from_value(input)
            .with_context(|| format!("reading input number {}", index + 1))?;
        inputs.push(input);
    }
    Ok(Ok(declared_input_slots(&inputs)?))
}

/// `input` with its type's kind, if it names one without its dimension, the kind of `dimension`,
/// and its default as many components long.
fn resolved_in(input: &serde_json::Value, dimension: Dimension) -> Result<serde_json::Value> {
    let mut input = input.clone();
    let family = input
        .pointer("/type/kind")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);
    let Some((resolved, family)) =
        family.and_then(|family| Some((kind_in_dimension(&family, dimension)?, family)))
    else {
        return Ok(input);
    };
    let kind = resolved.ok_or_else(|| {
        unsupported_error!("a `{family}` input in {dimension:?}: there is no such kind yet")
    })?;
    if let Some(slot_kind) = input.pointer_mut("/type/kind") {
        *slot_kind = serde_json::to_value(kind).internal_context("naming a kind")?;
    }
    if let Some(serde_json::Value::Array(components)) = input.pointer_mut("/default") {
        let length = match dimension {
            Dimension::Two => 2,
            Dimension::Three => 3,
        };
        components.resize(length, serde_json::Value::from(0.0));
    }
    Ok(input)
}

/// The kind `family`, a kind named without its dimension, is in `dimension`: `None` for a name
/// that is no family, `Some(None)` for a family `dimension` has no kind of.
fn kind_in_dimension(family: &str, dimension: Dimension) -> Option<Option<TypeKind>> {
    let (two, three) = match family {
        "Position" => (TypeKind::Position2D, Some(TypeKind::Position3D)),
        "Direction" => (TypeKind::Direction2D, Some(TypeKind::Direction3D)),
        "Vector" => (TypeKind::Vector2, Some(TypeKind::Vector3)),
        "Displacement" => (TypeKind::Displacement2D, None),
        _ => return None,
    };
    Some(match dimension {
        Dimension::Two => Some(two),
        Dimension::Three => three,
    })
}

/// The json5 block. Unknown keys are refused, so a misspelt key errors rather than being ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleDeclaration {
    /// Each a [`DeclaredInput`] once its dimension is resolved ([`resolved_in`]).
    #[serde(default)]
    inputs: Vec<serde_json::Value>,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::particles::{Field, StageKind, reflect_rule};

    const WANDER: &str = r#"
```md
Pushes each particle along a direction that turns over time.
```

```json5
{
    inputs: [
        {id: "strength", type: {kind: "Number"}, default: 0.5},
    ],
    attributes: [{id: "phase"}],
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
        assert!(file.doc.is_some());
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

    /// A kind named without its dimension is each dimension's own, its default as long.
    #[test]
    fn a_dimension_free_kind_follows_the_dimension() {
        let text = WANDER.replace(
            r#"{id: "strength", type: {kind: "Number"}, default: 0.5},"#,
            r#"{id: "strength", type: {kind: "Number"}, default: 0.5},
        {id: "toward", type: {kind: "Direction"}, default: [0, -1]},"#,
        );
        let rule = reflect_rule(&read_particle_rule(&text).unwrap().source).unwrap();
        let toward = |dimension| rule.inputs(dimension).unwrap()[1].clone();
        let (flat, deep) = (toward(Dimension::Two), toward(Dimension::Three));
        assert_eq!(
            flat.contract.slot_type().single_kind(),
            Some(&TypeKind::Direction2D)
        );
        assert_eq!(
            deep.contract.slot_type().single_kind(),
            Some(&TypeKind::Direction3D)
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

    /// No 3D displacement kind exists yet: a rule declaring one compiles in 2D only.
    #[test]
    fn a_dimension_free_kind_a_dimension_lacks_keeps_the_rule_out_of_it() {
        let offset = serde_json::json!({"id": "offset", "type": {"kind": "Displacement"}});
        assert!(matches!(inputs_in(&[offset], Dimension::Three), Ok(Err(_))));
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
