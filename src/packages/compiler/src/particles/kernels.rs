//! The WGSL of a particle system's kernels, composed with [`WgslComposer`] from its rules and its
//! [`ParticleSystemPlan`]: a prelude declaring the dimension's aliases, the parameters uniform and
//! one storage buffer per stored attribute, one part per rule instance, and an entry point running
//! one particle per invocation.

use super::generated::{parameter_wgsl_type, slot_parameter_functions_wgsl};
use super::{
    AttributeKey, Birth, Composition, Dimension, Field, ParticleSystemPlan, RuleInstance,
    SpawnSource, StageKind, StageStruct, Storage, SystemSource, WriteMode, Writer,
    attribute_wgsl_type, force_encoding, role_default_wgsl, role_encoding,
};
use crate::wgsl_composer::{PartNames, WgslComposer, WrittenNames};
use runtime::NodeId;
use slots::{ElementRole, InputSlot, SlotId};
use std::collections::{BTreeMap, HashMap, HashSet};
use utils::{OptionExt, Result};

/// A kernel's WGSL and what its bindings stand for.
pub struct Kernel {
    pub wgsl: String,
    /// The `parameters` uniform's fields: an update kernel's `dt`, the substep's, then one per
    /// input of the rules it calls.
    pub parameters: Vec<ParameterField>,
    /// The storage buffer of each stored attribute, by binding name.
    pub attribute_bindings: Vec<(AttributeKey, String)>,
    /// The population's columns a seeding kernel reads, by binding name.
    pub column_bindings: Vec<(ElementRole, String)>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ParameterField {
    pub name: String,
    pub rule: NodeId,
    pub slot: SlotId,
}

/// The update kernel: every rule's forces summed, the integration, the constraints in order,
/// then `evolve`, each attribute's writes composed as the plan says. Stores what it changed.
pub fn update_kernel(source: &SystemSource, plan: &ParticleSystemPlan) -> Result<Kernel> {
    let called: HashSet<NodeId> = (plan.forces.iter())
        .chain(&plan.constraints)
        .chain(&plan.evolve_order)
        .copied()
        .collect();
    compose_kernel(source, plan, Purpose::Update, &called, |entry| {
        entry.update_wgsl()
    })
}

/// The kernel giving `attribute` of a fixed population's particles its first value: from the
/// population's columns, then its Init rules in order. Stores that attribute only, so each
/// attribute's state is seeded on its own, the work it does not depend on left for the shader
/// compiler to remove.
pub fn seed_kernel(
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    attribute: &AttributeKey,
) -> Result<Kernel> {
    let birth = population_birth(plan)?;
    let columns = population_columns(source, birth);
    let called: HashSet<NodeId> = birth.init_order.iter().copied().collect();
    compose_kernel(
        source,
        plan,
        Purpose::Seed {
            columns: &columns,
            attribute,
        },
        &called,
        |entry| entry.seed_wgsl(birth, attribute),
    )
}

/// The roles of the population's columns a seeding kernel reads, in order: its
/// `column_bindings`.
pub fn population_columns(source: &SystemSource, birth: &Birth) -> Vec<ElementRole> {
    (source.populations.iter())
        .find(|population| SpawnSource::Population(population.id) == birth.source)
        .map(|population| population.roles.clone())
        .unwrap_or_default()
}

/// The births of a fixed population's particles.
pub fn population_birth(plan: &ParticleSystemPlan) -> Result<&Birth> {
    (plan.births.iter())
        .find(|birth| matches!(birth.source, SpawnSource::Population(_)))
        .internal_context("seeding a particle system with no population")
}

/// Every rule is named in the kernel - a custom attribute's local by its rule's index - but only
/// the rules in `called` are composed into it, with their inputs in its parameters.
fn compose_kernel(
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    purpose: Purpose,
    called: &HashSet<NodeId>,
    entry_wgsl: impl FnOnce(&Entry) -> Result<String>,
) -> Result<Kernel> {
    let rules = sorted_rules(source);
    let bindings = bindings(source, plan, &rules, called, purpose)?;
    let mut composer = WgslComposer::new(&bindings.prelude)?;
    let mut parts = HashMap::new();
    for (index, rule) in rules.iter().enumerate() {
        if !called.contains(&rule.id) {
            continue;
        }
        let slot_functions = slot_parameter_functions_wgsl(&value_inputs(rule), |input| {
            field_name(index, &input.contract.id)
        })?;
        let part = composer.add_part(&format!("{}\n{slot_functions}", rule.rule.wgsl))?;
        parts.insert(rule.id, (index, part));
    }
    let wgsl = composer.finish(|written| {
        entry_wgsl(&Entry {
            dimension: source.dimension,
            plan,
            rules: &rules,
            parts: &parts,
            written,
            attribute_bindings: &bindings.attribute_bindings,
            column_bindings: &bindings.column_bindings,
        })
    })?;
    Ok(Kernel {
        wgsl,
        parameters: bindings.parameters,
        attribute_bindings: bindings.attribute_bindings,
        column_bindings: bindings.column_bindings,
    })
}

fn sorted_rules<'a, 'b>(source: &'b SystemSource<'a>) -> Vec<&'b RuleInstance<'a>> {
    let mut rules: Vec<_> = source.rules.iter().collect();
    rules.sort_by_key(|rule| rule.id);
    rules
}

/// The inputs a rule reads at run time: its compile-time toggles shape the code instead.
fn value_inputs<'a>(rule: &'a RuleInstance) -> Vec<&'a InputSlot> {
    (rule.rule.inputs.iter())
        .filter(|input| !input.contract.compile_time)
        .collect()
}

fn field_name(rule_index: usize, slot: &SlotId) -> String {
    format!("rule{rule_index}_{slot}")
}

/// The prelude, its parameter fields and its storage bindings.
fn bindings(
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    rules: &[&RuleInstance],
    called: &HashSet<NodeId>,
    purpose: Purpose,
) -> Result<Bindings> {
    let mut wgsl = source.dimension.aliases_wgsl().to_owned();
    let mut parameters = Vec::new();
    // A seeding kernel runs once, outside any step.
    let mut fields = match purpose {
        Purpose::Update => String::from("    dt: f32,\n"),
        Purpose::Seed { .. } => String::new(),
    };
    for (index, rule) in rules.iter().enumerate() {
        if !called.contains(&rule.id) {
            continue;
        }
        for input in value_inputs(rule) {
            let name = field_name(index, &input.contract.id);
            fields += &format!("    {name}: {},\n", parameter_wgsl_type(input)?);
            parameters.push(ParameterField {
                name,
                rule: rule.id,
                slot: input.contract.id.clone(),
            });
        }
    }
    // A struct needs a member.
    if !fields.is_empty() {
        wgsl += &format!(
            "struct Parameters {{\n{fields}}}\n@group(0) @binding(0) var<uniform> parameters: Parameters;\n"
        );
    }
    let mut attribute_bindings = Vec::new();
    let mut column_bindings = Vec::new();
    let mut next_binding = 1u32;
    let mut binding = || {
        next_binding += 1;
        next_binding - 1
    };
    let bound = (plan.attributes.iter()).filter(|attribute| match purpose {
        Purpose::Update => attribute.storage != Storage::Folded,
        Purpose::Seed {
            attribute: seeded, ..
        } => attribute.key == *seeded,
    });
    for attribute in bound {
        let name = format!("attribute_{}", local_name(&attribute.key, rules)?);
        // The seeding kernel writes its attribute's first value.
        let access = match (purpose, attribute.storage) {
            (Purpose::Seed { .. }, _) | (Purpose::Update, Storage::ReadWrite) => "read_write",
            (Purpose::Update, Storage::ReadOnly | Storage::Folded) => "read",
        };
        wgsl += &format!(
            "@group(0) @binding({}) var<storage, {access}> {name}: array<{}>;\n",
            binding(),
            attribute_wgsl_type(attribute.encoding)?
        );
        attribute_bindings.push((attribute.key.clone(), name));
    }
    if let Purpose::Seed { columns, .. } = purpose {
        for role in columns {
            let name = format!("column_{}", role.slot_id());
            wgsl += &format!(
                "@group(0) @binding({}) var<storage, read> {name}: array<{}>;\n",
                binding(),
                attribute_wgsl_type(role_encoding(*role, source.dimension))?
            );
            column_bindings.push((*role, name));
        }
    }
    Ok(Bindings {
        prelude: wgsl,
        parameters,
        attribute_bindings,
        column_bindings,
    })
}

/// What a kernel is for, which decides what it binds.
#[derive(Clone, Copy)]
enum Purpose<'a> {
    Update,
    /// Gives `attribute` its first value, from the population's columns of these roles and the
    /// Init rules.
    Seed {
        columns: &'a [ElementRole],
        attribute: &'a AttributeKey,
    },
}

struct Bindings {
    prelude: String,
    parameters: Vec<ParameterField>,
    attribute_bindings: Vec<(AttributeKey, String)>,
    column_bindings: Vec<(ElementRole, String)>,
}

/// The entry point's local holding `key` while a particle is updated.
fn local_name(key: &AttributeKey, rules: &[&RuleInstance]) -> Result<String> {
    Ok(match key {
        AttributeKey::Role(role) => role.slot_id().to_string(),
        AttributeKey::Custom(id, attribute) => {
            let index = (rules.iter().position(|rule| rule.id == *id))
                .with_internal_context(|| format!("no rule {id} in the system"))?;
            format!("rule{index}_{attribute}")
        }
    })
}

struct Entry<'a> {
    dimension: Dimension,
    plan: &'a ParticleSystemPlan,
    rules: &'a [&'a RuleInstance<'a>],
    parts: &'a HashMap<NodeId, (usize, PartNames)>,
    written: &'a WrittenNames<'a>,
    attribute_bindings: &'a [(AttributeKey, String)],
    column_bindings: &'a [(ElementRole, String)],
}

impl Entry<'_> {
    fn update_wgsl(&self) -> Result<String> {
        let mut body = String::new();
        let count_binding = (self.attribute_bindings.first())
            .map(|(_, name)| name.as_str())
            .internal_context("a particle system stores no attribute")?;
        body += &format!(
            "    let index = id.x;\n    if index >= arrayLength(&{count_binding}) {{ return; }}\n"
        );
        body += &self.loads()?;

        // The aliases are gone from the written parts: naga resolves them.
        let vec = attribute_wgsl_type(force_encoding(self.dimension))?;
        body += &format!("    var force = {vec}();\n");
        let mut force_outputs = Vec::new();
        for id in &self.plan.forces {
            let output = self.call(*id, StageKind::Force, &mut body)?;
            body += &format!(
                "    force += {output}.{};\n",
                self.member(*id, StageKind::Force, "force")?
            );
            force_outputs.push((*id, output));
        }
        body += &self.compose_all(
            &self.plan.force_compositions,
            StageKind::Force,
            &force_outputs,
        )?;

        if self.plan.integrate {
            if !self.plan.forces.is_empty() {
                body += "    velocity += force * parameters.dt;\n";
            }
            body += "    position += velocity * parameters.dt;\n";
        }
        for id in &self.plan.constraints {
            let output = self.call(*id, StageKind::Constrain, &mut body)?;
            body += &self.assign_outputs(*id, StageKind::Constrain, &output)?;
        }
        body += &self.evolve()?;
        body += &self.stores()?;
        Ok(format!(
            "@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3u) {{\n{body}}}\n"
        ))
    }

    /// Each particle's first value of `seeded`: from its population's columns, the row's index as
    /// its id when the population has none, each other attribute's default, then the Init rules
    /// reaching it.
    fn seed_wgsl(&self, birth: &Birth, seeded: &AttributeKey) -> Result<String> {
        let count_binding = (self.attribute_bindings.first())
            .map(|(_, name)| name.as_str())
            .internal_context("a particle system stores no attribute")?;
        let mut body = format!(
            "    let index = id.x;\n    if index >= arrayLength(&{count_binding}) {{ return; }}\n"
        );
        for attribute in &self.plan.attributes {
            let local = local_name(&attribute.key, self.rules)?;
            let column = match &attribute.key {
                AttributeKey::Role(role) => (self.column_bindings.iter())
                    .find(|(candidate, _)| candidate == role)
                    .map(|(_, name)| format!("{name}[index]")),
                AttributeKey::Custom(..) => None,
            };
            let value = match (column, &attribute.key) {
                (Some(column), _) => column,
                (None, AttributeKey::Role(ElementRole::Id)) => "index".to_owned(),
                (None, _) => self.default_wgsl(attribute)?,
            };
            body += &format!("    var {local} = {value};\n");
        }
        body += &self.ordered_stage(&birth.init_order, &birth.compositions, StageKind::Init)?;
        body += &format!(
            "    {}[index] = {};\n",
            self.binding(seeded)?,
            local_name(seeded, self.rules)?
        );
        Ok(format!(
            "@compute @workgroup_size(64)\nfn main(@builtin(global_invocation_id) id: vec3u) {{\n{body}}}\n"
        ))
    }

    fn loads(&self) -> Result<String> {
        let mut loads = String::new();
        for attribute in &self.plan.attributes {
            let local = local_name(&attribute.key, self.rules)?;
            let value = match attribute.storage {
                Storage::Folded => self.default_wgsl(attribute)?,
                Storage::ReadOnly | Storage::ReadWrite => {
                    format!("{}[index]", self.binding(&attribute.key)?)
                }
            };
            loads += &format!("    var {local} = {value};\n");
        }
        Ok(loads)
    }

    fn default_wgsl(&self, attribute: &super::Attribute) -> Result<String> {
        match &attribute.key {
            AttributeKey::Role(role) => role_default_wgsl(*role, self.dimension),
            AttributeKey::Custom(..) => {
                Ok(format!("{}()", attribute_wgsl_type(attribute.encoding)?))
            }
        }
    }

    fn stores(&self) -> Result<String> {
        let mut stores = String::new();
        for attribute in &self.plan.attributes {
            if attribute.storage == Storage::ReadWrite {
                stores += &format!(
                    "    {}[index] = {};\n",
                    self.binding(&attribute.key)?,
                    local_name(&attribute.key, self.rules)?
                );
            }
        }
        Ok(stores)
    }

    /// `evolve` in order, each attribute composed once its last writer ran, so the rules reading
    /// it after see it composed.
    fn evolve(&self) -> Result<String> {
        self.ordered_stage(
            &self.plan.evolve_order,
            &self.plan.evolve_compositions,
            StageKind::Evolve,
        )
    }

    /// The rules of stage `kind` in `order`, each attribute composed once its last writer ran.
    fn ordered_stage(
        &self,
        order: &[NodeId],
        compositions: &BTreeMap<AttributeKey, Composition>,
        kind: StageKind,
    ) -> Result<String> {
        let mut body = String::new();
        let mut outputs = Vec::new();
        let last_writer: HashMap<&AttributeKey, NodeId> = (compositions.iter())
            .filter_map(|(key, composition)| {
                let writers = writer_ids(composition, kind);
                let last = order.iter().rev().find(|id| writers.contains(id))?;
                Some((key, *last))
            })
            .collect();
        for id in order {
            let output = self.call(*id, kind, &mut body)?;
            outputs.push((*id, output));
            for (key, composition) in compositions {
                if last_writer.get(key) == Some(id) {
                    body += &self.compose(key, composition, kind, &outputs)?;
                }
            }
        }
        Ok(body)
    }

    fn compose_all(
        &self,
        compositions: &BTreeMap<AttributeKey, Composition>,
        kind: StageKind,
        outputs: &[(NodeId, String)],
    ) -> Result<String> {
        let mut body = String::new();
        for (key, composition) in compositions {
            body += &self.compose(key, composition, kind, outputs)?;
        }
        Ok(body)
    }

    /// `key`'s writes in stage `kind`: the Set, then each Multiply, then each Add.
    fn compose(
        &self,
        key: &AttributeKey,
        composition: &Composition,
        kind: StageKind,
        outputs: &[(NodeId, String)],
    ) -> Result<String> {
        let local = local_name(key, self.rules)?;
        let value_of = |id: NodeId| -> Result<String> {
            let output = (outputs.iter())
                .find(|(writer, _)| *writer == id)
                .map(|(_, output)| output)
                .with_internal_context(|| format!("no output of {id} to compose {key:?}"))?;
            Ok(format!(
                "{output}.{}",
                self.member(id, kind, &field_label(key))?
            ))
        };
        let mut body = String::new();
        if let Some(Writer::Rule(id, _)) = composition.set {
            body += &format!("    {local} = {};\n", value_of(id)?);
        }
        for id in &composition.multiply {
            body += &format!("    {local} *= {};\n", value_of(*id)?);
        }
        for id in &composition.add {
            body += &format!("    {local} += {};\n", value_of(*id)?);
        }
        Ok(body)
    }

    /// A constraint's writes, each composed in sequence onto the previous constraints'.
    fn assign_outputs(&self, id: NodeId, kind: StageKind, output: &str) -> Result<String> {
        let rule = self.rule(id)?;
        let Some(fields) = (rule.rule.stage(kind)).and_then(|stage| stage.output.as_ref()) else {
            return Ok(String::new());
        };
        let mut body = String::new();
        for field in &fields.fields {
            let Some(key) = attribute_key(rule, field) else {
                continue;
            };
            if !self
                .plan
                .attributes
                .iter()
                .any(|attribute| attribute.key == key)
            {
                continue;
            }
            let operator = match rule.rule.write_mode(field) {
                WriteMode::Set => "=",
                WriteMode::Multiply => "*=",
                WriteMode::Add => "+=",
            };
            body += &format!(
                "    {} {operator} {output}.{};\n",
                local_name(&key, self.rules)?,
                self.member(id, kind, &field_label(&key))?
            );
        }
        Ok(body)
    }

    /// Calls `id`'s stage `kind` with its input struct built from the locals, binds its result
    /// and returns the binding's name.
    fn call(&self, id: NodeId, kind: StageKind, body: &mut String) -> Result<String> {
        let rule = self.rule(id)?;
        let (index, part) = self.part(id)?;
        let stage = rule
            .rule
            .stage(kind)
            .with_internal_context(|| format!("{id} has no stage {}", kind.function_name()))?;
        let arguments = match &stage.input {
            Some(input) => format!(
                "{}({})",
                self.written.part_item(part, &input.name)?,
                self.input_values(rule, input)?.join(", ")
            ),
            None => String::new(),
        };
        let output = format!("rule{index}_{}_out", kind.function_name());
        body.push_str(&format!(
            "    let {output} = {}({arguments});\n",
            self.written.part_item(part, kind.function_name())?
        ));
        Ok(output)
    }

    fn input_values(&self, rule: &RuleInstance, input: &StageStruct) -> Result<Vec<String>> {
        (input.fields.iter())
            .map(|field| match attribute_key(rule, field) {
                Some(key) => local_name(&key, self.rules),
                None => Ok("force".to_owned()),
            })
            .collect()
    }

    fn member(&self, id: NodeId, kind: StageKind, field: &str) -> Result<String> {
        let rule = self.rule(id)?;
        let (_, part) = self.part(id)?;
        let output = (rule.rule.stage(kind))
            .and_then(|stage| stage.output.as_ref())
            .with_internal_context(|| format!("{id}'s {} returns nothing", kind.function_name()))?;
        Ok(self
            .written
            .part_member(part, &output.name, field)?
            .to_owned())
    }

    fn rule(&self, id: NodeId) -> Result<&RuleInstance<'_>> {
        (self.rules.iter().find(|rule| rule.id == id).copied())
            .with_internal_context(|| format!("no rule {id} in the system"))
    }

    fn part(&self, id: NodeId) -> Result<&(usize, PartNames)> {
        (self.parts.get(&id)).with_internal_context(|| format!("no part composed for {id}"))
    }

    fn binding(&self, key: &AttributeKey) -> Result<&str> {
        (self.attribute_bindings.iter())
            .find(|(candidate, _)| candidate == key)
            .map(|(_, name)| name.as_str())
            .with_internal_context(|| format!("{key:?} has no buffer"))
    }
}

fn writer_ids(composition: &Composition, kind: StageKind) -> Vec<NodeId> {
    let set = match composition.set {
        Some(Writer::Rule(id, stage)) if stage == kind => Some(id),
        Some(Writer::Rule(..) | Writer::Population(_)) | None => None,
    };
    set.into_iter()
        .chain(composition.multiply.iter().copied())
        .chain(composition.add.iter().copied())
        .collect()
}

/// The name a rule's struct gives the field for `key`.
fn field_label(key: &AttributeKey) -> String {
    match key {
        AttributeKey::Role(role) => role.slot_id().to_string(),
        AttributeKey::Custom(_, attribute) => attribute.to_string(),
    }
}

fn attribute_key(rule: &RuleInstance, field: &Field) -> Option<AttributeKey> {
    match field {
        Field::Role(role) => Some(AttributeKey::Role(*role)),
        Field::Custom(id) => Some(AttributeKey::Custom(rule.id, id.clone())),
        Field::Force => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::{
        InitReach, ParticleRuleSource, ReflectedRule, plan_particle_system, reflect_rule,
    };
    use slots::{DeclaredInput, declared_input_slots};
    use std::collections::HashSet;

    const GRAVITY: &str = r"
struct ForceOut { force: Vec }
fn force() -> ForceOut { var down = Vec(); down.y = -strength(); return ForceOut(down); }
";
    const DRAG: &str = r"
struct ForceIn { velocity: Vec }
struct ForceOut { force: Vec }
fn force(p: ForceIn) -> ForceOut { return ForceOut(-amount() * p.velocity); }
";
    const FADE: &str = r"
struct EvolveIn { opacity: f32 }
struct EvolveOut { opacity: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(0.99); }
";
    const INIT_VELOCITY: &str = r"
struct InitOut { velocity: Vec }
fn init() -> InitOut { var sideways = Vec(); sideways.x = speed(); return InitOut(sideways); }
";

    /// Each attribute is seeded by a kernel of its own, binding its buffer and the population's
    /// columns; only the Init rules reach it, and only they have parameters in it.
    #[test]
    fn a_seeding_kernel_stores_one_attribute_from_the_columns_and_the_init_rules() {
        let gravity = rule(GRAVITY, "strength");
        let init_velocity = rule(INIT_VELOCITY, "speed");
        let source = SystemSource {
            dimension: Dimension::Two,
            rules: vec![instance(1, &gravity), instance(2, &init_velocity)],
            populations: vec![crate::particles::Population {
                id: NodeId::new(0, 9),
                roles: vec![ElementRole::Position],
            }],
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let velocity = AttributeKey::Role(ElementRole::Velocity);
        let kernel = seed_kernel(&source, &plan, &velocity).unwrap();
        assert!(
            naga::front::wgsl::parse_str(&kernel.wgsl).is_ok(),
            "{}",
            kernel.wgsl
        );
        assert_eq!(
            (kernel.attribute_bindings.iter())
                .map(|(key, _)| key)
                .collect::<Vec<_>>(),
            vec![&velocity]
        );
        assert_eq!(kernel.column_bindings.len(), 1);
        assert!(
            (kernel.parameters.iter()).all(|parameter| parameter.rule == NodeId::new(0, 2)),
            "{:?}",
            kernel.parameters
        );
        assert!(
            update_kernel(&source, &plan)
                .unwrap()
                .parameters
                .iter()
                .all(|parameter| parameter.rule == NodeId::new(0, 1))
        );
    }

    #[test]
    fn the_update_kernel_composes_forces_integration_and_evolve() {
        let gravity = rule(GRAVITY, "strength");
        let drag = rule(DRAG, "amount");
        let fade = rule(FADE, "unused");
        let source = SystemSource {
            dimension: Dimension::Two,
            rules: vec![
                instance(1, &gravity),
                instance(2, &drag),
                instance(3, &fade),
            ],
            populations: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let kernel = update_kernel(&source, &plan).unwrap();
        assert!(
            naga::front::wgsl::parse_str(&kernel.wgsl).is_ok(),
            "{}",
            kernel.wgsl
        );
        assert_eq!(kernel.parameters.len(), 3);
        assert!(
            (kernel.attribute_bindings.iter())
                .any(|(key, _)| *key == AttributeKey::Role(slots::ElementRole::Position))
        );
    }

    fn rule(wgsl: &str, input: &str) -> ReflectedRule {
        let declared: Vec<DeclaredInput> = serde_json::from_str(&format!(
            r#"[{{"id": "{input}", "type": {{"kind": "Number"}}, "default": 1.0}}]"#
        ))
        .unwrap();
        reflect_rule(&ParticleRuleSource {
            wgsl: wgsl.to_owned(),
            inputs: declared_input_slots(&declared).unwrap(),
            attributes: Vec::new(),
            multiply: Vec::new(),
            add: Vec::new(),
            hard: false,
            min_rate_hz: None,
        })
        .unwrap()
    }

    fn instance(counter: u64, rule: &ReflectedRule) -> RuleInstance<'_> {
        RuleInstance {
            id: NodeId::new(0, counter),
            rule,
            undriven: HashSet::new(),
            reach: InitReach::AllSources,
        }
    }
}
