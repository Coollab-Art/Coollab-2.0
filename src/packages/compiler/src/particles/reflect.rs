//! What a rule declares and what its WGSL holds: its outputs playing simulation roles
//! (`slots::SimulationRole`), each a WGSL function of its id whose parameters read the particle,
//! and whose returned members write it, by role (`slots::ValueRole`) - checked against the code in
//! each dimension, through `WgslComposer`, its imports resolved through its holder's modules.

use super::generated::{
    built_in_names, rule_prelude_wgsl, slot_function_names, slot_functions_wgsl,
};
use super::taint::{StageReach, slots_reaching_result};
use super::{
    AttributeKey, DeclaredAttribute, Derived, Dimension, MAX_ITERATIONS, Need, ParticleRuleSource,
    ParticleShape, RuleOutput, SizePart, attribute_encoding_of, attribute_wgsl_type,
    force_encoding, role_encoding_in_rule,
};
use crate::shader_interface::shader_layout_of;
use crate::wgsl_composer::{PartNames, SharedModuleResolver, WgslComposer};
use naga::common::wgsl::TypeContext;
use naga::keywords::wgsl::{BUILTIN_IDENTIFIER_SET, RESERVED_SET};
use naga::{
    AddressSpace, Block, Function, Handle, Module, Scalar, ScalarKind, Span, Statement, Type,
    TypeInner,
};
use runtime::operations::verify_rate;
use serde::Deserialize;
use slots::prelude::{BoolValue, FrequencyValue, Value};
use slots::{
    Accepts, BoolWidth, Compose, Condition, DeclaredEncoding, EditingSpec, ElementRole, Encoding,
    InputSlot, InputSlotContract, Interface, LeafType, Returns, RoleMember, SimulationRole, SlotId,
    ValueRole, ValueType, Whose,
};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use strum::IntoEnumIterator;
use utils::{
    OptionExt, Result, ResultExt, first_duplicate, internal_error, unsupported_error, user_error,
};

/// A rule's stages, declared in the order a step runs them: [`ReflectedRule::stages`] is sorted by
/// it. Each is the output playing its simulation role ([`StageKind::of_role`]).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug, strum::EnumIter)]
pub enum StageKind {
    /// How many particles a spawner creates this step.
    EmitCount,
    /// Whether a spawner ended: it creates no more particles, so its system
    /// finishes once they are gone. A spawner without it never ends.
    Ended,
    Spawn,
    Init,
    /// What a particle takes of one of its neighbours, summed over them all for the stage taking
    /// the sum: a neighbour rule's (`Neighbors`).
    Interact,
    Force,
    Constrain,
    Evolve,
    /// Whether a particle dies.
    Kill,
}

impl StageKind {
    /// Whether a filter on its rule decides which particles it runs for (`ParticleFilter`): every
    /// stage over a particle, never the spawning ones, which have no particle to test yet.
    pub fn is_filtered(self) -> bool {
        match self {
            StageKind::EmitCount | StageKind::Ended | StageKind::Spawn => false,
            StageKind::Init
            | StageKind::Interact
            | StageKind::Force
            | StageKind::Constrain
            | StageKind::Evolve
            | StageKind::Kill => true,
        }
    }

    /// The stage of an output playing `role`.
    pub fn of_role(role: SimulationRole) -> Self {
        match role {
            SimulationRole::EmitCount => StageKind::EmitCount,
            SimulationRole::Ended => StageKind::Ended,
            SimulationRole::Spawn => StageKind::Spawn,
            SimulationRole::Init => StageKind::Init,
            SimulationRole::Interact => StageKind::Interact,
            SimulationRole::Force => StageKind::Force,
            SimulationRole::Constraint => StageKind::Constrain,
            SimulationRole::Evolve => StageKind::Evolve,
            SimulationRole::Kill => StageKind::Kill,
        }
    }

    /// The role an output plays to be this stage.
    pub fn role(self) -> SimulationRole {
        match self {
            StageKind::EmitCount => SimulationRole::EmitCount,
            StageKind::Ended => SimulationRole::Ended,
            StageKind::Spawn => SimulationRole::Spawn,
            StageKind::Init => SimulationRole::Init,
            StageKind::Interact => SimulationRole::Interact,
            StageKind::Force => SimulationRole::Force,
            StageKind::Constrain => SimulationRole::Constraint,
            StageKind::Evolve => SimulationRole::Evolve,
            StageKind::Kill => SimulationRole::Kill,
        }
    }
}

/// What a stage reads or writes of a particle.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Field {
    /// Never `size`, a derived attribute.
    Role(ElementRole),
    /// Summed over the rules' `force` stages, then integrated.
    Force,
    /// Read only.
    Derived(Derived),
    SizePart(SizePart),
    /// One of the rule's own attributes.
    Custom(SlotId),
}

impl Field {
    /// The field a parameter or a member playing `role` reads or writes; `None` for what a
    /// system passes rather than a particle holds (`rng`, `interact`).
    pub fn of_role(role: &ValueRole) -> Option<Self> {
        Some(match role {
            ValueRole::Element(ElementRole::Size) => Field::Derived(Derived::Size),
            ValueRole::Element(role) => Field::Role(*role),
            ValueRole::NormalizedAge => Field::Derived(Derived::NormalizedAge),
            ValueRole::BaseSize => Field::SizePart(SizePart::BaseSize),
            ValueRole::Scale => Field::SizePart(SizePart::Scale),
            ValueRole::Force => Field::Force,
            ValueRole::Attribute(id) => Field::Custom(id.clone()),
            ValueRole::Rng | ValueRole::Interact => return None,
        })
    }

    /// Its name, as a role's: what a parameter or a member is named in the WGSL by default.
    pub fn name(&self) -> SlotId {
        match self {
            Field::Role(role) => role.slot_id(),
            Field::Force => SlotId::normalized_from("force"),
            Field::Derived(derived) => derived.name(),
            Field::SizePart(part) => part.name(),
            Field::Custom(id) => id.clone(),
        }
    }

    /// The attribute it is, shared by every rule: `None` for a custom attribute, which is its
    /// rule instance's, and for `force`, which no particle keeps.
    pub fn shared_attribute(&self) -> Option<AttributeKey> {
        match self {
            Field::Role(role) => Some(AttributeKey::Role(*role)),
            Field::Derived(derived) => Some(AttributeKey::Derived(*derived)),
            Field::SizePart(part) => Some(AttributeKey::SizePart(*part)),
            Field::Force | Field::Custom(_) => None,
        }
    }

    /// The role whose `drive_<role>` toggle turns a rule's writes of it on and off
    /// (`AttributeKey::driven_by`); `None` for a field no toggle drives.
    pub fn driven_by(&self) -> Option<ElementRole> {
        self.shared_attribute()?.driven_by()
    }
}

/// What a stage's function takes as one of its parameters, in order.
#[derive(Clone, PartialEq, Debug)]
pub enum StageParameter {
    /// The particle's field, in the encoding its parameter declares.
    Own(Field, DeclaredEncoding),
    /// The neighbour's field, for `interact`.
    Other(Field, DeclaredEncoding),
    /// Its random state, `ptr<function, u32>`, one per call (`280-Particle Random Draws.md`).
    Rng,
    /// What its rule's `interact` returned, summed over the neighbours.
    Sum,
}

/// A member a stage writes.
#[derive(Clone, PartialEq, Debug)]
pub struct StageMember {
    pub field: Field,
    /// Its name in the struct the function returns.
    pub name: String,
    pub write_mode: WriteMode,
    /// What its code writes it in.
    pub encoding: DeclaredEncoding,
}

/// What a stage writes.
#[derive(Clone, PartialEq, Debug)]
pub struct StageOutput {
    /// The name of the struct its function returns; `None` when it returns its one member's value.
    pub struct_name: Option<String>,
    pub members: Vec<StageMember>,
}

impl StageOutput {
    pub fn fields(&self) -> impl Iterator<Item = &Field> {
        self.members.iter().map(|member| &member.field)
    }

    pub fn member(&self, field: &Field) -> Option<&StageMember> {
        self.members.iter().find(|member| member.field == *field)
    }
}

/// What a neighbour rule reads of the other particles: those within its reach, each given with
/// the particle to its `interact`, whose results are summed for the one stage taking the sum.
#[derive(Clone, PartialEq, Debug)]
pub struct Neighbors {
    pub reach: NeighborReach,
    pub sum: NeighborSum,
    /// The stage taking the sum: `force`, or `constrain`, which then reads its neighbours where
    /// the step's integration put them.
    pub sum_taker: StageKind,
}

/// How far a neighbour rule's neighbours are at most: `{radius: "<input id>"}` or `"touching"`
/// in its json5 block.
#[derive(Clone, PartialEq, Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum NeighborReach {
    /// The radius its input of this id gives: a run-time Number.
    Radius(SlotId),
    /// As far as two particles may be while their shapes touch: the largest extent alive, which
    /// the system computes each step from every particle's `size` and its shape.
    Touching,
}

/// The struct `interact` returns, summed field by field over a particle's neighbours, from zero.
#[derive(Clone, PartialEq, Debug)]
pub struct NeighborSum {
    pub name: String,
    /// Each a number or a vector of numbers.
    pub fields: Vec<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Stage {
    pub kind: StageKind,
    /// The name of its WGSL function: its output's id.
    pub function: String,
    pub parameters: Vec<StageParameter>,
    /// `None` for `emit_count`, `ended`, `interact` and `kill`, which return a count, a verdict
    /// and a neighbour's share.
    pub output: Option<StageOutput>,
    /// It takes a random state (`StageParameter::Rng`): a kernel calling it creates one first.
    pub draws_random: bool,
    /// The inputs it reads, itself or through a helper: those a kernel calling it takes.
    pub reads: HashSet<SlotId>,
    /// The fields of its output it writes a number known at compile time to, each with that
    /// number: those its only `return` gives a literal (Never Die's `lifetime`).
    pub constant_writes: Vec<(Field, f64)>,
}

impl Stage {
    /// The particle's fields it reads.
    pub fn own_fields(&self) -> impl Iterator<Item = &Field> {
        self.parameters
            .iter()
            .filter_map(|parameter| match parameter {
                StageParameter::Own(field, _) => Some(field),
                StageParameter::Other(..) | StageParameter::Rng | StageParameter::Sum => None,
            })
    }

    /// The neighbour's fields it reads: an `interact`'s.
    pub fn other_fields(&self) -> impl Iterator<Item = &Field> {
        self.parameters
            .iter()
            .filter_map(|parameter| match parameter {
                StageParameter::Other(field, _) => Some(field),
                StageParameter::Own(..) | StageParameter::Rng | StageParameter::Sum => None,
            })
    }

    pub fn written_fields(&self) -> impl Iterator<Item = &Field> {
        self.output.iter().flat_map(StageOutput::fields)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct CustomAttribute {
    pub id: SlotId,
    pub public: bool,
    /// Its encoding in each dimension the rule supports: a `Vector` attribute is a `vec2` in one
    /// and a `vec3` in the other.
    pub encodings: Vec<(Dimension, Encoding)>,
}

#[derive(Clone, Debug)]
pub struct ReflectedRule {
    pub stages: Vec<Stage>,
    /// Its authored inputs, then a `drive_<role>` toggle per role it writes, in each dimension
    /// it compiles and type-checks in, at least one, in order: they differ only in the ValueType of
    /// an input following the dimension.
    pub interfaces: Vec<(Dimension, Vec<InputSlot>)>,
    pub attributes: Vec<CustomAttribute>,
    /// Its `constrain` must hold at the end of a step, so runs after the soft ones.
    pub hard: bool,
    /// Positive and finite.
    pub min_rate: Option<FrequencyValue>,
    /// At most [`MAX_ITERATIONS`], for a rule defining `constrain`.
    pub iterations: Option<NonZeroU32>,
    /// What it reads of its neighbours, for a rule that needs them.
    pub neighbors: Option<Neighbors>,
    /// Its code names `PARTICLE_SHAPE_IS_BOX`: a kernel composing it declares it.
    pub names_shape: bool,
    /// Its output functions and helpers as written, which a kernel composes.
    pub wgsl: String,
    /// What its code's imports resolve through, which a kernel composing it resolves them with.
    pub modules: SharedModuleResolver,
}

/// How a rule's write composes with other rules' writes to the same attribute: one Set, then
/// every Multiply, then every Add.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum WriteMode {
    Set,
    Multiply,
    Add,
}

impl WriteMode {
    fn of(compose: Compose) -> Self {
        match compose {
            Compose::Set => WriteMode::Set,
            Compose::Multiply => WriteMode::Multiply,
            Compose::Add => WriteMode::Add,
        }
    }
}

impl ReflectedRule {
    /// The dimensions it compiles and type-checks in.
    pub fn dimensions(&self) -> impl Iterator<Item = Dimension> + '_ {
        self.interfaces.iter().map(|(dimension, _)| *dimension)
    }

    pub fn supports(&self, dimension: Dimension) -> bool {
        self.dimensions().any(|supported| supported == dimension)
    }

    /// Its inputs in `dimension`; `None` where it does not compile.
    pub fn inputs(&self, dimension: Dimension) -> Option<&[InputSlot]> {
        (self.interfaces.iter())
            .find(|(supported, _)| *supported == dimension)
            .map(|(_, inputs)| inputs.as_slice())
    }

    pub fn stage(&self, kind: StageKind) -> Option<&Stage> {
        self.stages.iter().find(|stage| stage.kind == kind)
    }

    /// Whether it spawns particles: it declares how many to emit (`emit_count`).
    pub fn is_spawner(&self) -> bool {
        self.stage(StageKind::EmitCount).is_some()
    }

    /// Whether one of its stages draws random numbers: a kernel calling it then reads the step
    /// index.
    pub fn draws_random(&self) -> bool {
        self.stages.iter().any(|stage| stage.draws_random)
    }
}

/// The encoding a rule's code reads or writes `field` in, in `dimension`, as `declared`, what its
/// parameter or member declares beside it, says: a role's own unless it has a choice
/// (`role_encoding_in_rule`), a custom attribute's of `attributes`.
pub(super) fn view_encoding(
    field: &Field,
    declared: &DeclaredEncoding,
    dimension: Dimension,
    attributes: &[CustomAttribute],
) -> Result<Encoding> {
    let undeclared = |encoding: Encoding| {
        if *declared == DeclaredEncoding::default() {
            Ok(encoding)
        } else {
            Err(user_error!(
                "`{}` declares a `space`, an `alpha` or a `unit`, which it has no choice of",
                field.name()
            )
            .fix("remove them"))
        }
    };
    match field {
        Field::Role(role) => role_encoding_in_rule(*role, dimension, declared),
        Field::Force => undeclared(force_encoding(dimension)),
        Field::Derived(derived) => undeclared(derived.encoding(dimension)),
        Field::SizePart(part) => undeclared(part.encoding(dimension)),
        Field::Custom(id) => {
            let encoding = (attributes.iter())
                .find(|attribute| attribute.id == *id)
                .and_then(|attribute| {
                    (attribute.encodings.iter())
                        .find(|(candidate, _)| *candidate == dimension)
                        .map(|(_, encoding)| *encoding)
                })
                .with_internal_context(|| format!("the attribute `{id}` in {dimension:?}"))?;
            undeclared(encoding)
        }
    }
}

/// Errors name the lines of `source.wgsl`; a rule supporting neither dimension gets the 3D
/// attempt's.
pub fn reflect_rule(source: &ParticleRuleSource) -> Result<ReflectedRule> {
    verify_declarations(source)?;
    let mut supported = Vec::new();
    let mut last_error = None;
    for dimension in Dimension::iter() {
        let inputs = source.inputs.get(dimension);
        let attributes = match custom_attributes_in(source, dimension) {
            Ok(attributes) => attributes,
            Err(error) => {
                last_error = Some(error);
                continue;
            }
        };
        match reflect_in_dimension(source, inputs, &attributes, dimension) {
            Ok(reflection) => supported.push((dimension, reflection, inputs.clone())),
            Err(error) => last_error = Some(error),
        }
    }
    // Stages and fields are declared, so every dimension finds the same ones.
    let Some((_, first, _)) = supported.first() else {
        return Err(last_error.unwrap_or_else(|| internal_error!("no dimension was tried")));
    };
    let stages = first.stages.clone();
    let neighbors = first.neighbors.clone();
    let names_shape = first.names_shape;
    let attributes = (source.attributes.iter())
        .map(|declaration| {
            let encodings = (supported.iter())
                .map(|(dimension, _, _)| Ok((*dimension, declaration.encoding(*dimension)?)))
                .collect::<Result<_>>()?;
            Ok(CustomAttribute {
                id: declaration.id.clone(),
                public: declaration.public,
                encodings,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let interfaces = (supported.iter())
        .map(|(dimension, reflection, inputs)| {
            let interface = Interface {
                inputs: conditioned(inputs, &reflection.slot_uses)
                    .chain(drive_toggles(&stages))
                    .collect(),
                outputs: Vec::new(),
                functions: Vec::new(),
            };
            interface.verify()?;
            Ok((*dimension, interface.inputs))
        })
        .collect::<Result<Vec<_>>>()?;
    let defines = |kind| stages.iter().any(|stage: &Stage| stage.kind == kind);
    let written = |kind| -> Vec<Field> {
        (stages.iter())
            .find(|stage: &&Stage| stage.kind == kind)
            .map(|stage| stage.written_fields().cloned().collect())
            .unwrap_or_default()
    };
    let spawned = written(StageKind::Spawn);
    if let Some(both) = written(StageKind::Init)
        .iter()
        .find(|field| spawned.contains(field))
    {
        return Err(user_error!(
            "the Brick writes `{}` in both `spawn` and `init`, for its own births twice",
            both.name()
        )
        .fix("write it in one of them"));
    }
    if defines(StageKind::Spawn) && !defines(StageKind::EmitCount) {
        return Err(
            user_error!("the Brick has a `spawn` output but no `emit_count`").fix(
                r#"add an output `{role: "emit_count"}`, `fn emit_count() -> u32`: it says how many particles `spawn` writes"#,
            ),
        );
    }
    if defines(StageKind::Ended) && !defines(StageKind::EmitCount) {
        return Err(
            user_error!("the Brick has an `ended` output but no `emit_count`")
                .fix("remove `ended`: only a Brick creating particles ends"),
        );
    }
    let constraint = (source.outputs.iter())
        .find_map(|output| output.constraint.clone())
        .unwrap_or_default();
    if let Some(iterations) = constraint.iterations
        && iterations.get() > MAX_ITERATIONS
    {
        return Err(user_error!(
            "the constraint asks for {iterations} iterations, above the {MAX_ITERATIONS} a step may run"
        )
        .fix("ask for fewer, or raise the system's minimum rate: smaller steps converge too"));
    }
    let min_rate = (source.outputs.iter())
        .filter_map(RuleOutput::min_rate)
        .cloned()
        .reduce(|highest, rate| if rate.0 > highest.0 { rate } else { highest });
    Ok(ReflectedRule {
        stages,
        interfaces,
        attributes,
        hard: constraint.hard,
        min_rate,
        iterations: constraint.iterations,
        neighbors,
        names_shape,
        wgsl: source.wgsl.clone(),
        modules: source.modules.clone(),
    })
}

/// What the json5 block declares, checked before any code is read: each output's parameters and
/// members (`SimulationFunction::verify`), its options, one output per role, the attributes.
fn verify_declarations(source: &ParticleRuleSource) -> Result<()> {
    let ids = source.attributes.iter().map(|attribute| &attribute.id);
    if let Some(duplicate) = first_duplicate(ids) {
        return Err(
            user_error!("two attributes have the id `{duplicate}`").fix("rename one of them")
        );
    }
    for attribute in &source.attributes {
        let id = attribute.id.as_str();
        if ValueRole::named(id).is_ok() {
            return Err(
                user_error!("the attribute `{id}` is named like a role").fix(
                    "rename it: a parameter or a member of that role already means what every Brick reads or writes by it",
                ),
            );
        }
    }
    if source.outputs.is_empty() {
        return Err(internal_error!(
            "a rule of no output playing a simulation role"
        ));
    }
    for output in &source.outputs {
        let id = output.id();
        let in_output = || format!("in the output `{id}`");
        output
            .function
            .verify(output.role)
            .with_context(in_output)?;
        output.verify_options().with_context(in_output)?;
        if let Some(rate) = output.min_rate() {
            verify_rate(rate)
                .context("its minimum rate")
                .with_context(in_output)?;
        }
        let names_attribute = |role: &ValueRole| match role {
            ValueRole::Attribute(attribute) => Some(attribute.clone()),
            _ => None,
        };
        let returned = output.function.returned_members(output.role);
        let attributes = (output.function.parameters.iter())
            .filter_map(|parameter| names_attribute(&parameter.role))
            .chain(
                returned
                    .iter()
                    .filter_map(|member| names_attribute(&member.role)),
            );
        for attribute in attributes {
            if !(source.attributes.iter()).any(|declared| declared.id == attribute) {
                return Err(user_error!(
                    "it names the attribute `{attribute}`, which the Brick does not declare"
                )
                .fix(format!(
                    r#"declare it in its `attributes`: `{{id: "{attribute}", type: "Number"}}`"#
                )))
                .with_context(in_output);
            }
        }
    }
    if let Some(duplicate) = first_duplicate(source.outputs.iter().map(RuleOutput::id)) {
        return Err(user_error!("two outputs have the id `{duplicate}`").fix("rename one of them"));
    }
    // TODO(Particles) two outputs of one role in a Brick (a wind and a drag), once a system calls
    // a stage per output rather than per role.
    if let Some(duplicate) = first_duplicate(source.outputs.iter().map(|output| output.role)) {
        return Err(unsupported_error!(
            "a Brick with two outputs playing `{duplicate}` in a particle scene"
        )
        .fix("keep one, or put the other in a Brick of its own"));
    }
    let names = |attribute: &SlotId| {
        source.outputs.iter().any(|output| {
            let named = |role: &ValueRole| *role == ValueRole::Attribute(attribute.clone());
            output
                .function
                .parameters
                .iter()
                .any(|parameter| named(&parameter.role))
                || (output.function.returned_members(output.role).iter())
                    .any(|member| named(&member.role))
        })
    };
    if let Some(unnamed) = (source.attributes.iter()).find(|attribute| !names(&attribute.id)) {
        return Err(user_error!(
            "the attribute `{}` is read or written by no output",
            unnamed.id
        )
        .fix("read or write it in an output, or remove it"));
    }
    Ok(())
}

/// The custom attributes of `source` in `dimension`, their encodings there alone.
fn custom_attributes_in(
    source: &ParticleRuleSource,
    dimension: Dimension,
) -> Result<Vec<CustomAttribute>> {
    (source.attributes.iter())
        .map(|declaration: &DeclaredAttribute| {
            Ok(CustomAttribute {
                id: declaration.id.clone(),
                public: declaration.public,
                encodings: vec![(dimension, declaration.encoding(dimension)?)],
            })
        })
        .collect()
}

/// Each input's generated functions named apart from the rule's outputs, the words they would
/// clash with, and each other's.
fn verify_input_names(
    inputs: &[InputSlot],
    outputs: &[RuleOutput],
    dimension: Dimension,
) -> Result<()> {
    let built_in_names = built_in_names(dimension)?;
    let mut generated = Vec::new();
    for input in inputs {
        let id = input.contract.id.as_str();
        for name in slot_function_names(input) {
            let name = name.as_str();
            if outputs.iter().any(|output| output.id().as_str() == name) {
                return Err(user_error!(
                    "the input `{id}` is read through `{name}`, an output's function"
                )
                .fix("rename it: its generated function would clash with the output's"));
            }
            if built_in_names.iter().any(|built_in| built_in == name) {
                return Err(user_error!(
                    "the input `{id}` is read through `{name}`, a built-in function's name"
                )
                .fix("rename it: a Brick calls the built-in through that name"));
            }
            if RESERVED_SET.contains(name) || BUILTIN_IDENTIFIER_SET.contains(name) {
                return Err(user_error!(
                    "the input `{id}` is read through `{name}`, a word of WGSL"
                )
                .fix("rename it: it is read through a WGSL function of that name"));
            }
            generated.push(name.to_owned());
        }
    }
    if let Some(duplicate) = first_duplicate(generated.iter()) {
        return Err(
            user_error!("two inputs are read through the same function, `{duplicate}`")
                .fix("rename one of them"),
        );
    }
    Ok(())
}

/// `inputs`, each with its `used_when`: a hand-written condition ANDed with the derived one, which
/// over-approximates where the slot is used, so it never makes the input look unused while it is.
fn conditioned<'a>(
    inputs: &'a [InputSlot],
    slot_uses: &'a [SlotUse],
) -> impl Iterator<Item = InputSlot> + 'a {
    inputs.iter().zip(slot_uses).map(|(input, slot_use)| {
        let mut input = input.clone();
        input.contract.used_when = match (input.contract.used_when.take(), slot_use.condition()) {
            (Some(written), Some(derived)) => Some(Condition::AllOf(vec![written, derived])),
            (written, derived) => written.or(derived),
        };
        input
    })
}

/// What the attempt in one dimension found.
struct DimensionReflection {
    stages: Vec<Stage>,
    /// Per authored input, in order.
    slot_uses: Vec<SlotUse>,
    neighbors: Option<Neighbors>,
    names_shape: bool,
}

/// The rule's code composed as a kernel composes it, in `dimension`, with the shape's constant
/// unless `shape` is `None`: its part, and the code it was given as.
fn composed_rule(
    source: &ParticleRuleSource,
    part_wgsl: &str,
    dimension: Dimension,
    shape: Option<ParticleShape>,
) -> Result<(WgslComposer, PartNames)> {
    let mut composer = WgslComposer::new(&rule_prelude_wgsl(dimension, shape))?;
    let part = composer.add_part(part_wgsl, &[], &source.modules)?;
    Ok((composer, part))
}

fn reflect_in_dimension(
    source: &ParticleRuleSource,
    inputs: &[InputSlot],
    attributes: &[CustomAttribute],
    dimension: Dimension,
) -> Result<DimensionReflection> {
    verify_input_names(inputs, &source.outputs, dimension)?;
    // The inputs' functions after the code, so its lines stay the file's.
    let part_wgsl = format!("{}\n{}", source.wgsl, slot_functions_wgsl(inputs)?);
    let (composer, part) = composed_rule(
        source,
        &part_wgsl,
        dimension,
        Some(ParticleShape::default()),
    )
    .context("in the wgsl block")?;
    // Its code names the shape's constant if it compiles only where the constant is declared: a
    // name the shader compiler resolves, whatever the folding it does then.
    let names_shape = composed_rule(source, &part_wgsl, dimension, None).is_err();
    let module = composer.module();
    let reader = OutputReader {
        module,
        part: &part,
        text: &part_wgsl,
        dimension,
        attributes,
    };
    let function_names: Vec<Vec<String>> = inputs.iter().map(slot_function_names).collect();
    let slot_functions: HashMap<Handle<Function>, usize> = (function_names.iter().enumerate())
        .flat_map(|(slot, names)| {
            (names.iter())
                .filter_map(|name| part.find_function(name))
                .map(move |function| (function.handle(), slot))
        })
        .collect();
    // A neighbour rule's `interact` reads its radius, which picks the neighbours whose results
    // are summed, whatever its code does with it.
    let reach = neighbor_reach(source, inputs)?;
    let radius = match &reach {
        Some(NeighborReach::Radius(radius)) => {
            (inputs.iter()).position(|input| input.contract.id == *radius)
        }
        Some(NeighborReach::Touching) | None => None,
    };
    let sum_type = (source.outputs.iter())
        .find(|output| output.role == SimulationRole::Interact)
        .map(|interact| reader.function(interact))
        .transpose()?
        .map(|(_, function, line)| {
            let result = (function.result.as_ref()).ok_or_else(|| {
                user_error!(
                    "line {line}: `{}` returns nothing",
                    function_label(function)
                )
                .fix("return a struct of numbers, summed over the neighbours")
            })?;
            Ok::<_, utils::Error>((result.ty, line))
        })
        .transpose()?;
    let mut stages = Vec::new();
    let mut slot_uses = vec![SlotUse::Unread; inputs.len()];
    for output in &source.outputs {
        let kind = StageKind::of_role(output.role);
        let (handle, function, line) = reader.function(output)?;
        let mut stage = reader
            .stage(output, function, line, sum_type.map(|(ty, _)| ty))
            .with_context(|| format!("in the output `{}`", output.id()))?;
        let called = called_functions(module, function);
        stage.reads = (inputs.iter().zip(&function_names))
            .filter(|(_, names)| {
                (names.iter())
                    .filter_map(|name| part.find_function(name))
                    .any(|slot_function| called.contains(&slot_function.handle()))
            })
            .map(|(input, _)| input.contract.id.clone())
            .collect();
        let mut reach = slots_reaching_result(module, &module.functions[handle], &slot_functions);
        if let (StageKind::Interact, Some(radius)) = (kind, radius) {
            stage.reads.insert(inputs[radius].contract.id.clone());
            for field in &mut reach.fields {
                field.insert(radius);
            }
        }
        record_slot_uses(&stage, &reach, &mut slot_uses);
        stages.push(stage);
    }
    stages.sort_by_key(|stage| stage.kind);
    let neighbors = match (sum_type, reach) {
        (None, None) => None,
        (None, Some(_)) => {
            return Err(internal_error!(
                "a rule needing its neighbours with no `interact`"
            ));
        }
        (Some(_), None) => return Err(internal_error!("an `interact` of no reach")),
        (Some((sum_type, line)), Some(reach)) => Some(Neighbors {
            reach,
            sum: neighbor_sum(module, &part, sum_type, line)?,
            sum_taker: sum_taker(&stages, line)?,
        }),
    };
    Ok(DimensionReflection {
        stages,
        slot_uses,
        neighbors,
        names_shape,
    })
}

/// How far the neighbours its `interact` output `needs` are - for a radius, a run-time Number
/// input it declares - or `None` for a rule needing no neighbours.
fn neighbor_reach(
    source: &ParticleRuleSource,
    inputs: &[InputSlot],
) -> Result<Option<NeighborReach>> {
    let Some(options) = (source.outputs.iter()).find_map(|output| output.interact.as_ref()) else {
        return Ok(None);
    };
    let Need::Neighbors { reach } = &options.needs;
    let NeighborReach::Radius(radius) = reach else {
        return Ok(Some(reach.clone()));
    };
    let input = (inputs.iter())
        .find(|input| input.contract.id == *radius)
        .ok_or_else(|| {
            user_error!(
                "its neighbours' radius is the input `{radius}`, which the Brick does not declare"
            )
            .fix("name one of its inputs, a Number")
        })?;
    if input.contract.compile_time
        || input.contract.slot_type().single_value_type() != Some(&ValueType::Number)
    {
        return Err(
            user_error!("its neighbours' radius, the input `{radius}`, is no Number")
                .fix("name a Number input"),
        );
    }
    Ok(Some(NeighborReach::Radius(radius.clone())))
}

/// The one stage taking the sum of what `interact`, at `line`, returns.
fn sum_taker(stages: &[Stage], line: usize) -> Result<StageKind> {
    let takers: Vec<StageKind> = (stages.iter())
        .filter(|stage| stage.parameters.contains(&StageParameter::Sum))
        .map(|stage| stage.kind)
        .collect();
    match takers.as_slice() {
        [] => Err(user_error!(
            "line {line}: no output takes the sum of what `interact` returns"
        )
        .fix(r#"take it as a parameter of the force or the constraint: `{id: "neighbors", role: "interact"}`"#)),
        [kind] => Ok(*kind),
        [..] => Err(user_error!(
            "line {line}: two outputs take the sum of what `interact` returns"
        )
        .fix("take it in one of them")),
    }
}

/// The struct `sum_type` `interact` returns at `line`, each field of which is summed.
fn neighbor_sum(
    module: &Module,
    part: &PartNames,
    sum_type: Handle<Type>,
    line: usize,
) -> Result<NeighborSum> {
    let (Some(name), TypeInner::Struct { members, .. }) =
        (part.name_of_type(sum_type), &module.types[sum_type].inner)
    else {
        return Err(user_error!(
            "line {line}: `interact` returns something other than a struct of its own"
        )
        .fix("return a struct of numbers, summed over the neighbours"));
    };
    let fields = members
        .iter()
        .map(|member| {
            let field =
                (member.name.clone()).internal_context("a WGSL struct member has a name")?;
            if !is_summable(&module.types[member.ty].inner) {
                return Err(user_error!(
                    "line {line}: the field `{field}` of `{name}` is a `{}`, which is not summed",
                    module.types.type_to_string(member.ty)
                )
                .fix("make it an `f32`, an `i32`, a `u32` or a vector of them"));
            }
            Ok(field)
        })
        .collect::<Result<_>>()?;
    Ok(NeighborSum {
        name: name.to_owned(),
        fields,
    })
}

/// Whether a value of `inner` adds up with `+`: a 32-bit number, or a vector of them.
fn is_summable(inner: &TypeInner) -> bool {
    let is_number = |scalar: &Scalar| {
        scalar.width == 4
            && matches!(
                scalar.kind,
                ScalarKind::Float | ScalarKind::Sint | ScalarKind::Uint
            )
    };
    match inner {
        TypeInner::Scalar(scalar) | TypeInner::Vector { scalar, .. } => is_number(scalar),
        _ => false,
    }
}

/// The numbers `function`'s only `return` gives `output`'s members, each with its field: the
/// value returned, or the struct's members composed.
fn constant_writes(
    module: &Module,
    function: &Function,
    output: &StageOutput,
) -> Vec<(Field, f64)> {
    let returns: Vec<Handle<naga::Expression>> = (function.body.iter())
        .filter_map(|statement| match statement {
            Statement::Return { value } => *value,
            _ => None,
        })
        .collect();
    let ([value], true) = (returns.as_slice(), function.body.iter().all(is_flat)) else {
        return Vec::new();
    };
    let literal = |expression: Handle<naga::Expression>| match function.expressions[expression] {
        naga::Expression::Literal(naga::Literal::F32(number)) => Some(f64::from(number)),
        naga::Expression::Literal(naga::Literal::AbstractFloat(number)) => Some(number),
        _ => None,
    };
    let Some(struct_type) = &output.struct_name else {
        let [member] = output.members.as_slice() else {
            return Vec::new();
        };
        return literal(*value)
            .map(|number| vec![(member.field.clone(), number)])
            .unwrap_or_default();
    };
    let naga::Expression::Compose { components, ty } = &function.expressions[*value] else {
        return Vec::new();
    };
    let TypeInner::Struct { members, .. } = &module.types[*ty].inner else {
        return Vec::new();
    };
    let _ = struct_type;
    (members.iter().zip(components))
        .filter_map(|(member, component)| {
            let field = output
                .members
                .iter()
                .find(|declared| Some(declared.name.as_str()) == member.name.as_deref())?;
            Some((field.field.clone(), literal(*component)?))
        })
        .collect()
}

/// A statement holding no other: a body made of them runs straight through.
fn is_flat(statement: &Statement) -> bool {
    !matches!(
        statement,
        Statement::Block(_)
            | Statement::If { .. }
            | Statement::Switch { .. }
            | Statement::Loop { .. }
    )
}

/// The functions `function` calls, itself or through the functions it calls.
fn called_functions(module: &Module, function: &Function) -> HashSet<Handle<Function>> {
    let mut called = HashSet::new();
    add_called(module, &function.body, &mut called);
    called
}

fn add_called(module: &Module, block: &Block, called: &mut HashSet<Handle<Function>>) {
    for statement in block.iter() {
        match statement {
            Statement::Call { function, .. } => {
                if called.insert(*function) {
                    add_called(module, &module.functions[*function].body, called);
                }
            }
            Statement::Block(inner) => add_called(module, inner, called),
            Statement::If { accept, reject, .. } => {
                add_called(module, accept, called);
                add_called(module, reject, called);
            }
            Statement::Switch { cases, .. } => {
                for case in cases {
                    add_called(module, &case.body, called);
                }
            }
            Statement::Loop {
                body, continuing, ..
            } => {
                add_called(module, body, called);
                add_called(module, continuing, called);
            }
            _ => {}
        }
    }
}

// What a slot reaches, over the stages.
#[derive(Clone, PartialEq, Debug)]
enum SlotUse {
    /// Nothing: a slot declared and never read is its author's business, not a reason to grey
    /// it out, so it is used like one always used.
    Unread,
    /// Only roles, so it is used while one of them is driven.
    Roles(HashSet<ElementRole>),
    /// A count, a verdict, a force or a custom attribute, which no toggle turns off.
    Always,
}

impl SlotUse {
    fn add_role(&mut self, role: ElementRole) {
        match self {
            SlotUse::Unread => *self = SlotUse::Roles(HashSet::from([role])),
            SlotUse::Roles(roles) => {
                roles.insert(role);
            }
            SlotUse::Always => {}
        }
    }

    /// When it is used, in terms of the rule's toggles.
    fn condition(&self) -> Option<Condition> {
        let SlotUse::Roles(roles) = self else {
            return None;
        };
        let mut toggles: Vec<Condition> = ElementRole::iter()
            .filter(|role| roles.contains(role))
            .map(|role| Condition::IsTrue(drive_toggle_id(role)))
            .collect();
        // `Roles` holds at least the role that made it.
        match toggles.len() {
            0 | 1 => toggles.pop(),
            _ => Some(Condition::AnyOf(toggles)),
        }
    }
}

/// Adds what `stage` gives each slot: `reach.fields` holds one set per member of the struct it
/// returns, in the struct's order (`StageReach`), or one for any other result.
fn record_slot_uses(stage: &Stage, reach: &StageReach, slot_uses: &mut [SlotUse]) {
    for slot in &reach.stored_in_globals {
        if let Some(slot_use) = slot_uses.get_mut(*slot) {
            *slot_use = SlotUse::Always;
        }
    }
    let members = (stage.output.as_ref()).map_or(&[][..], |output| output.members.as_slice());
    for (index, slots) in reach.fields.iter().enumerate() {
        // A struct's members are ordered as the code declares them; one member is the value.
        let role = (stage.output.as_ref())
            .and_then(|output| match &output.struct_name {
                None => members.first(),
                Some(_) => output.members.get(index),
            })
            .and_then(|member| member.field.driven_by());
        for slot in slots {
            if let Some(slot_use) = slot_uses.get_mut(*slot) {
                match role {
                    Some(role) => slot_use.add_role(role),
                    None => *slot_use = SlotUse::Always,
                }
            }
        }
    }
}

/// Reads the functions of a rule's outputs in the module composing it.
struct OutputReader<'a> {
    module: &'a Module,
    part: &'a PartNames,
    /// The part's WGSL, its code's lines first.
    text: &'a str,
    dimension: Dimension,
    attributes: &'a [CustomAttribute],
}

/// What a WGSL function names itself, for an error.
fn function_label(function: &Function) -> String {
    function.name.clone().unwrap_or_default()
}

impl<'a> OutputReader<'a> {
    /// The function computing `output`, and its line.
    fn function(&self, output: &RuleOutput) -> Result<(Handle<Function>, &'a Function, usize)> {
        let id = output.id();
        let handle = self
            .part
            .find_function(id.as_str())
            .ok_or_else(|| {
                user_error!("the code declares no `fn {id}`, the output `{id}`'s").fix(format!(
                    "declare the function computing it as `fn {id}`, or give the output the `id` of its function"
                ))
            })?
            .handle();
        let line = self.line(self.module.functions.get_span(handle));
        Ok((handle, &self.module.functions[handle], line))
    }

    /// The stage `output` is, its function `function` at `line` verified against what it declares,
    /// `sum_type` the struct its rule's `interact` returns.
    fn stage(
        &self,
        output: &RuleOutput,
        function: &Function,
        line: usize,
        sum_type: Option<Handle<Type>>,
    ) -> Result<Stage> {
        let id = output.id();
        let declared = &output.function.parameters;
        let found: Vec<&str> = (function.arguments.iter())
            .map(|argument| {
                (argument.name.as_deref())
                    .and_then(|name| self.part.written_name(name))
                    .unwrap_or_default()
            })
            .collect();
        let named: Vec<&str> = declared
            .iter()
            .map(|parameter| parameter.id.as_str())
            .collect();
        if found != named {
            let undeclared = found.iter().find(|name| !named.contains(name));
            let error = user_error!(
                "line {line}: `fn {id}` takes ({}), but its output declares the parameters ({})",
                found.join(", "),
                named.join(", ")
            );
            return Err(match undeclared {
                Some(&"rng") => error.fix(
                    r#"declare its random state in its `parameters`: `{role: "rng"}`"#,
                ),
                Some(name) => error.fix(format!(
                    "declare `{name}` in its `parameters`, by its role, or remove it from the function"
                )),
                None => error.fix("take the declared parameters, in the declared order"),
            });
        }
        let mut parameters = Vec::new();
        for (parameter, argument) in declared.iter().zip(&function.arguments) {
            let name = parameter.id.as_str();
            let in_parameter = || format!("line {line}: in the parameter `{name}`");
            let read = match (&parameter.role, parameter.of) {
                (ValueRole::Rng, _) => {
                    let is_state = matches!(
                        self.module.types[argument.ty].inner,
                        TypeInner::Pointer { base, space: AddressSpace::Function }
                            if self.module.types[base].inner == TypeInner::Scalar(Scalar::U32)
                    );
                    if !is_state {
                        return Err(user_error!(
                            "it is a `{}`",
                            self.module.types.type_to_string(argument.ty)
                        )
                        .fix("make it a `ptr<function, u32>`, which the random functions take"))
                        .with_context(in_parameter);
                    }
                    StageParameter::Rng
                }
                (ValueRole::Interact, _) => {
                    if Some(argument.ty) != sum_type {
                        return Err(user_error!("it is not what the `interact` output returns")
                            .fix("make it the struct `interact` returns"))
                        .with_context(in_parameter);
                    }
                    StageParameter::Sum
                }
                (role, whose) => {
                    let field = Field::of_role(role)
                        .internal_context("a role of no field")
                        .with_context(in_parameter)?;
                    self.verify_type(argument.ty, &field, &parameter.encoding)
                        .with_context(in_parameter)?;
                    match whose {
                        Whose::Own => StageParameter::Own(field, parameter.encoding),
                        Whose::Other => StageParameter::Other(field, parameter.encoding),
                    }
                }
            };
            parameters.push(read);
        }
        let result = function.result.as_ref().map(|result| result.ty);
        let returns_scalar = |scalar: Scalar, what: &str| -> Result<()> {
            match result {
                Some(ty) if self.module.types[ty].inner == TypeInner::Scalar(scalar) => Ok(()),
                _ => Err(user_error!("line {line}: `fn {id}` does not return {what}")
                    .fix(format!("return {what}"))),
            }
        };
        let output_written = match output.role {
            SimulationRole::EmitCount => {
                returns_scalar(Scalar::U32, "a `u32`, the count")?;
                None
            }
            SimulationRole::Ended | SimulationRole::Kill => {
                returns_scalar(Scalar::BOOL, "a `bool`, the verdict")?;
                None
            }
            // Its struct is read as the neighbours' sum.
            SimulationRole::Interact => None,
            SimulationRole::Spawn
            | SimulationRole::Init
            | SimulationRole::Force
            | SimulationRole::Constraint
            | SimulationRole::Evolve => {
                let result = result.ok_or_else(|| {
                    user_error!("line {line}: `fn {id}` returns nothing")
                        .fix("return what its output declares")
                })?;
                Some(self.output(output, result, line)?)
            }
        };
        let constant_writes = (output_written.as_ref())
            .map(|written| constant_writes(self.module, function, written))
            .unwrap_or_default();
        Ok(Stage {
            kind: StageKind::of_role(output.role),
            function: id.to_string(),
            draws_random: parameters.contains(&StageParameter::Rng),
            parameters,
            output: output_written,
            reads: HashSet::new(),
            constant_writes,
        })
    }

    /// What `output` writes, its function returning `result` at `line`: its one member's value,
    /// or a struct of a member per declared one, named after it.
    fn output(
        &self,
        output: &RuleOutput,
        result: Handle<Type>,
        line: usize,
    ) -> Result<StageOutput> {
        let member = |declared: &RoleMember| -> Result<StageMember> {
            Ok(StageMember {
                field: Field::of_role(&declared.role)
                    .internal_context("a role written of no field")?,
                name: declared.id.to_string(),
                write_mode: WriteMode::of(declared.compose),
                encoding: declared.encoding,
            })
        };
        let returned = output.function.returned_members(output.role);
        let one = match &output.function.returns {
            Returns::Implied | Returns::One(_) => true,
            Returns::Members(_) => false,
        };
        if one {
            let [declared] = returned.as_slice() else {
                return Err(internal_error!(
                    "one member returned, not {}",
                    returned.len()
                ));
            };
            let written = member(declared)?;
            self.verify_type(result, &written.field, &written.encoding)
                .with_context(|| format!("line {line}: in what `fn {}` returns", output.id()))?;
            return Ok(StageOutput {
                struct_name: None,
                members: vec![written],
            });
        }
        let (Some(struct_name), TypeInner::Struct { members, .. }) = (
            self.part.name_of_type(result),
            &self.module.types[result].inner,
        ) else {
            return Err(user_error!(
                "line {line}: `fn {}` returns no struct of its own, while its output declares several members",
                output.id()
            )
            .fix("return a struct of a member per declared one, named after it"));
        };
        let mut written = Vec::new();
        for found in members {
            let name = found.name.as_deref().unwrap_or_default();
            let declared = (returned.iter())
                .find(|declared| declared.id.as_str() == name)
                .ok_or_else(|| {
                    user_error!(
                        "line {line}: the struct `{struct_name}` has a member `{name}`, which the output does not declare"
                    )
                    .fix("declare it among its returned `members`, by its role, or remove it")
                })?;
            let declared = member(declared)?;
            self.verify_type(found.ty, &declared.field, &declared.encoding)
                .with_context(|| {
                    format!("line {line}: in the member `{name}` of `{struct_name}`")
                })?;
            written.push(declared);
        }
        if let Some(missing) = (returned.iter()).find(|declared| {
            !written
                .iter()
                .any(|member| member.name == declared.id.as_str())
        }) {
            return Err(user_error!(
                "line {line}: the struct `{struct_name}` has no member `{}`, which the output declares",
                missing.id
            )
            .fix("add it to the struct"));
        }
        Ok(StageOutput {
            struct_name: Some(struct_name.to_owned()),
            members: written,
        })
    }

    /// Errs when `ty` does not hold `field` as its code reads it, `declared` beside it.
    fn verify_type(
        &self,
        ty: Handle<Type>,
        field: &Field,
        declared: &DeclaredEncoding,
    ) -> Result<()> {
        let expected = view_encoding(field, declared, self.dimension, self.attributes)?;
        let found = attribute_encoding_of(&self.module.types[ty].inner);
        if found.is_some() && found == shader_layout_of(&expected) {
            Ok(())
        } else {
            Err(
                user_error!("it is a `{}`", self.module.types.type_to_string(ty))
                    .fix(format!("make it a `{}`", attribute_wgsl_type(expected)?)),
            )
        }
    }

    fn line(&self, span: Span) -> usize {
        (span.to_range())
            .and_then(|range| self.text.get(..range.start))
            .map_or(0, |before| before.matches('\n').count() + 1)
    }
}

/// The id of the compile-time toggle turning a rule's writes of `role` on and off.
pub fn drive_toggle_id(role: ElementRole) -> SlotId {
    SlotId::normalized_from(&format!("drive_{}", role.slot_id()))
}

/// A `drive_<role>` toggle per role a stage writes, in the roles' order: `size`'s for its parts.
fn drive_toggles(stages: &[Stage]) -> Vec<InputSlot> {
    let written = |role: ElementRole| {
        (stages.iter()).any(|stage| {
            stage
                .written_fields()
                .any(|field| field.driven_by() == Some(role))
        })
    };
    ElementRole::iter()
        .filter(|role| written(*role))
        .map(drive_toggle)
        .collect()
}

/// The toggle turning writes of `role` on and off ([`drive_toggle_id`]).
pub fn drive_toggle(role: ElementRole) -> InputSlot {
    compile_time_toggle(drive_toggle_id(role), format!("Drive {}", role.label()))
}

/// A toggle compiled in, labelled `label`: a compile-time Bool, on by default.
pub fn compile_time_toggle(id: SlotId, label: String) -> InputSlot {
    let mut contract = InputSlotContract::new(
        id,
        LeafType::single(ValueType::Bool),
        Accepts::only(Encoding::Bool(BoolWidth::Native)),
    );
    contract.compile_time = true;
    let mut toggle =
        InputSlot::new(contract).with_default(Value::Bool(BoolValue(true)), EditingSpec::default());
    toggle.label = Some(label);
    toggle
}

/// Whether the compile-time toggle `toggle` is off: its value `set` on the UiNode, else its
/// default.
pub fn toggle_is_off(toggle: &InputSlot, set: Option<&Value>) -> bool {
    matches!(
        set.or(toggle.default.as_ref()),
        Some(Value::Bool(BoolValue(false)))
    )
}
