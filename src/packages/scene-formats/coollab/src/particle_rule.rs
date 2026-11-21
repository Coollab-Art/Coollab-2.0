//! A particle rule file (`.clbparticlerule`): a ```json5 block declaring the rule (its
//! description, inputs and custom attributes), and a ```wgsl block of its stage functions,
//! nothing outside them. Each block is parsed on its file's lines, so the errors of json5 and naga
//! name the file's.

use compiler::particles::{AttributeDeclaration, ParticleRuleSource};
use serde::Deserialize;
use slots::{DeclaredInput, SlotId, declared_input_slots};
use utils::{Result, ResultExt, parse_exact_code_blocks, user_error};

/// A particle rule file as read: what the compiler reflects, and what the menu shows.
#[derive(Clone, Debug)]
pub struct ParticleRuleFile {
    pub description: Option<String>,
    pub source: ParticleRuleSource,
}

pub fn read_particle_rule(text: &str) -> Result<ParticleRuleFile> {
    let [json5_block, wgsl_block] = parse_exact_code_blocks(text, ["json5", "wgsl"])?;
    let declaration: RuleDeclaration = json5::from_str(&json5_block.code_on_its_file_lines())
        .map_err(|error| user_error!("the json5 block does not read: {error}"))?;
    let inputs = declared_input_slots(&declaration.inputs).context("in the json5 block")?;
    Ok(ParticleRuleFile {
        description: declaration.description,
        source: ParticleRuleSource {
            wgsl: wgsl_block.code_on_its_file_lines(),
            inputs,
            attributes: declaration
                .attributes
                .into_iter()
                .map(|attribute| AttributeDeclaration {
                    id: attribute.id,
                    public: attribute.public,
                })
                .collect(),
        },
    })
}

/// The json5 block. Unknown keys are refused, so a key arrives with the code that reads it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleDeclaration {
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    inputs: Vec<DeclaredInput>,
    #[serde(default)]
    attributes: Vec<DeclaredAttribute>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredAttribute {
    id: SlotId,
    #[serde(default)]
    public: bool,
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
    fn an_unknown_json5_key_is_refused() {
        let text = WANDER.replace("attributes:", "atributes:");
        assert!(read_particle_rule(&text).is_err());
    }

    #[test]
    fn a_wgsl_error_names_the_file_s_line() {
        let text = WANDER.replace("p.phase + 0.1", "p.phase + undeclared");
        let file = read_particle_rule(&text).unwrap();
        let message = reflect_rule(&file.source).unwrap_err().to_string();
        let line = WANDER
            .lines()
            .position(|line| line.contains("p.phase + 0.1"))
            .unwrap()
            + 1;
        assert!(message.contains(&format!("wgsl:{line}:")), "{message}");
    }
}
