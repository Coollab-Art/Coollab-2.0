//! A particle rule file (`.clbparticlerule`): a ```json5 block declaring the rule (its
//! description, inputs and custom attributes), and a ```wgsl block of its stage functions,
//! nothing outside them. Each block is parsed on its file's lines, so the errors of json5 and naga
//! name the file's.

use compiler::particles::{DeclaredAttribute, ParticleRuleSource};
use serde::Deserialize;
use slots::{DeclaredInput, SlotId, declared_input_slots};
use utils::{Result, ResultExt, parse_exact_code_blocks};

#[derive(Clone, Debug)]
pub struct ParticleRuleFile {
    pub description: Option<String>,
    pub source: ParticleRuleSource,
}

pub fn read_particle_rule(text: &str) -> Result<ParticleRuleFile> {
    let [json5_block, wgsl_block] = parse_exact_code_blocks(text, ["json5", "wgsl"])?;
    let declaration: RuleDeclaration = json5::from_str(&json5_block.code_on_its_file_lines())
        .context("reading the json5 block")?;
    let inputs = declared_input_slots(&declaration.inputs).context("in the json5 block")?;
    Ok(ParticleRuleFile {
        description: declaration.description,
        source: ParticleRuleSource {
            wgsl: wgsl_block.code_on_its_file_lines(),
            inputs,
            attributes: declaration.attributes,
            multiply: declaration.multiply,
            add: declaration.add,
            hard: declaration.hard,
            min_rate_hz: declaration.min_rate_hz,
        },
    })
}

/// The json5 block. Unknown keys are refused, so a misspelt key errors rather than being ignored.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleDeclaration {
    #[serde(default)]
    description: Option<String>,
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
    min_rate_hz: Option<f64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::particles::{Field, StageKind, reflect_rule};

    const WANDER: &str = r#"
```json5
{
    description: "Pushes each particle along a direction that turns over time.",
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
        assert!(file.description.is_some());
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
    fn a_minimum_rate_is_read_from_the_json5_block() {
        let text = WANDER.replace(
            "attributes: [{id: \"phase\"}],",
            "attributes: [{id: \"phase\"}], min_rate_hz: 60,",
        );
        let file = read_particle_rule(&text).unwrap();
        assert_eq!(file.source.min_rate_hz, Some(60.0));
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
