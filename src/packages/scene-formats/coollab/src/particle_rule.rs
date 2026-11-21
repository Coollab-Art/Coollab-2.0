//! A particle rule file (`.clbparticlerule`): a ```json5 block declaring the rule (its inputs
//! and custom attributes), a ```wgsl block of its stage functions, and optionally a ```md block
//! documenting it (`utils::DOC_BLOCK_LANGUAGE`), nothing outside them. Each block is parsed on its file's lines, so the errors of json5 and naga
//! name the file's.

use compiler::particles::{DeclaredAttribute, ParticleRuleSource, ReflectedRule, reflect_rule};
use scene_format::{FileFormat, ReadBy, SceneId};
use serde::{Deserialize, Serialize};
use slots::prelude::FrequencyValue;
use slots::{DeclaredInput, Interface, SlotId, declared_input_slots};
use std::path::Path;
use utils::{Result, ResultExt, doc_block, parse_code_file, without_bom};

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

    /// Its [`rule_pins`], reflecting it.
    pub fn interface(&self) -> Result<Interface> {
        Ok(rule_pins(&self.reflect()?))
    }
}

/// The pins of a UiNode placing `rule`: its inputs, its `drive_<role>` toggles among them.
pub fn rule_pins(rule: &ReflectedRule) -> Interface {
    Interface {
        inputs: rule.inputs.clone(),
        outputs: Vec::new(),
        functions: Vec::new(),
    }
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
    let inputs = declared_input_slots(&declaration.inputs).context("in the json5 block")?;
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

/// The json5 block. Unknown keys are refused, so a misspelt key errors rather than being ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleDeclaration {
    #[serde(default)]
    inputs: Vec<DeclaredInput>,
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
