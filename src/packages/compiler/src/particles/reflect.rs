//! What a rule declares and what its WGSL holds: its outputs playing simulation roles
//! (`slots::SimulationRole`), each a WGSL function of its id whose parameters read the particle,
//! and whose returned members write it, by role (`slots::ValueRole`) - checked against the code in
//! the dimension of the system placing it, through `WgslComposer`, its imports resolved through its
//! holder's modules. A holder keeps a [`ParticleRule`]: what it declares, and its code reflected
//! in each dimension.

use super::generated::{
    built_in_names, rule_prelude_wgsl, slot_function_names, slot_functions_wgsl,
};
use super::taint::{StageReach, slots_reaching_result};
use super::{
    AttributeKey, ConstraintOptions, DeclaredAttribute, Derived, Dimension, MAX_ITERATIONS,
    ParticleRuleSource, RoleOptions, RuleOutput, SizePart, attribute_encoding_of,
    attribute_wgsl_type, force_encoding, highest_min_rate, role_code_encoding,
};
use crate::shader_interface::shader_layout_of;
use crate::wgsl_composer::{
    CodeEnvironment, PartNames, SharedModuleResolver, WgslComposer, line_of,
};
use naga::common::wgsl::TypeContext;
use naga::keywords::wgsl::{BUILTIN_IDENTIFIER_SET, RESERVED_SET};
use naga::{
    AddressSpace, Block, Function, Handle, Module, Scalar, ScalarKind, Statement, Type, TypeInner,
};
use runtime::operations::verify_rate;
use slots::prelude::{BoolValue, FrequencyValue, Value};
use slots::{
    Accepts, BoolWidth, ClockRole, Compose, Condition, DeclaredEncoding, EditingSpec, ElementRole,
    Encoding, InputSlot, InputSlotContract, Interface, LeafType, PerDimension, Returns, RoleMember,
    SimulationRole, SimulationValue, SlotId, ValueRole, ValueType, Whose, error_in_both_dimensions,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use strum::IntoEnumIterator;
use utils::{
    OptionExt, Result, ResultExt, first_duplicate, internal_error, unsupported_error, user_error,
};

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
    /// system passes rather than a particle holds (`rng`, `interact`, `particle_shape`, its clock).
    pub fn of_role(role: &ValueRole) -> Option<Self> {
        Some(match role {
            ValueRole::Element(ElementRole::Size) => Field::Derived(Derived::Size),
            ValueRole::Element(role) => Field::Role(*role),
            ValueRole::Simulation(SimulationValue::NormalizedAge) => {
                Field::Derived(Derived::NormalizedAge)
            }
            ValueRole::Simulation(SimulationValue::BaseSize) => Field::SizePart(SizePart::BaseSize),
            ValueRole::Simulation(SimulationValue::Scale) => Field::SizePart(SizePart::Scale),
            ValueRole::Simulation(SimulationValue::Force) => Field::Force,
            ValueRole::Attribute(id) => Field::Custom(id.clone()),
            ValueRole::Simulation(
                SimulationValue::Rng | SimulationValue::Interact | SimulationValue::ParticleShape,
            )
            | ValueRole::Clock(_) => return None,
        })
    }

    /// Its name, as a role's: what a parameter or a member is named in the WGSL by default.
    pub fn name(&self) -> SlotId {
        match self {
            Field::Role(role) => role.slot_id(),
            Field::Force => ValueRole::Simulation(SimulationValue::Force).name(),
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
    /// A field of the particle, or of the neighbour for `interact`, in the encoding its parameter
    /// declares.
    Field {
        field: Field,
        of: Whose,
        encoding: DeclaredEncoding,
    },
    /// Its random state, `ptr<function, u32>`, one per call (`280-Particle Random Draws.md`).
    Rng,
    /// What its rule's `interact` returned, summed over the neighbours.
    NeighborSum,
    /// The duration of the step calling it, in seconds, an `f32`: a substep's when it substeps.
    StepDuration,
    /// The shape of its system's particles, a `u32` (`ParticleShape::index`).
    ParticleShape,
}

/// A member a stage writes.
#[derive(Clone, PartialEq, Debug)]
pub struct StageMember {
    pub field: Field,
    /// Its name in the struct the function returns.
    pub name: String,
    pub compose: Compose,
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
    /// The stage taking the sum: `force`, or `constraint`, which then reads its neighbours where
    /// the step's integration put them.
    pub sum_taker: SimulationRole,
}

/// How far a neighbour rule's neighbours are at most.
#[derive(Clone, PartialEq, Debug)]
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
    pub kind: SimulationRole,
    /// Its output's id.
    pub function_name: String,
    pub parameters: Vec<StageParameter>,
    /// `None` for `emit_count`, `ended`, `interact` and `kill`, which return a count, a verdict
    /// and a neighbour's share.
    pub output: Option<StageOutput>,
    /// The inputs it reads, itself or through a helper: those a kernel calling it takes.
    pub reads: HashSet<SlotId>,
    /// The fields of its output it writes a number known at compile time to, each with that
    /// number: those its only `return` gives a literal (Never Die's `lifetime`).
    pub constant_writes: Vec<(Field, f64)>,
}

impl Stage {
    /// The particle's fields it reads.
    pub fn own_fields(&self) -> impl Iterator<Item = &Field> {
        self.fields_of(Whose::Own)
    }

    /// The neighbour's fields it reads: an `interact`'s.
    pub fn other_fields(&self) -> impl Iterator<Item = &Field> {
        self.fields_of(Whose::Other)
    }

    fn fields_of(&self, whose: Whose) -> impl Iterator<Item = &Field> {
        (self.parameters.iter()).filter_map(move |parameter| match parameter {
            StageParameter::Field { field, of, .. } if *of == whose => Some(field),
            StageParameter::Field { .. }
            | StageParameter::Rng
            | StageParameter::NeighborSum
            | StageParameter::StepDuration
            | StageParameter::ParticleShape => None,
        })
    }

    pub fn written_fields(&self) -> impl Iterator<Item = &Field> {
        self.output.iter().flat_map(StageOutput::fields)
    }

    /// Whether it takes a random state (`StageParameter::Rng`): a kernel calling it creates one
    /// first.
    pub fn takes_rng(&self) -> bool {
        self.parameters.contains(&StageParameter::Rng)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct CustomAttribute {
    pub id: SlotId,
    pub public: bool,
    /// In its rule's dimension: a `Vector` attribute is a `vec2` in 2D, a `vec3` in 3D.
    pub encoding: Encoding,
}

/// What a rule's code holds in one dimension ([`ParticleRule::reflected_in`]): read from its code
/// composed in that dimension.
#[derive(Clone, Debug)]
pub struct ReflectedRule {
    pub dimension: Dimension,
    pub stages: Vec<Stage>,
    /// Its interface's inputs ([`ParticleRule::interface`]), as `dimension` reads them
    /// (`InputSlot::in_dimension`), its toggles included.
    pub inputs: Vec<InputSlot>,
    pub attributes: Vec<CustomAttribute>,
    /// What it reads of its neighbours, for a rule that needs them.
    pub neighbors: Option<Neighbors>,
}

impl ReflectedRule {
    /// Its inputs, its toggles included.
    pub fn inputs(&self) -> &[InputSlot] {
        &self.inputs
    }

    pub fn stage(&self, kind: SimulationRole) -> Option<&Stage> {
        self.stages.iter().find(|stage| stage.kind == kind)
    }

    /// Whether one of its stages draws random numbers: a kernel calling it then reads the step
    /// index.
    pub fn draws_random(&self) -> bool {
        self.stages.iter().any(Stage::takes_rng)
    }
}

/// The encoding a rule's code reads or writes `field` in, in `dimension`, as `declared`, what its
/// parameter or member declares beside it, says: a role's own unless it has a choice
/// (`role_code_encoding`), a custom attribute's of `attributes`.
pub(super) fn code_encoding(
    field: &Field,
    declared: &DeclaredEncoding,
    dimension: Dimension,
    attributes: &[DeclaredAttribute],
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
        Field::Role(role) => role_code_encoding(*role, dimension, declared),
        Field::Force => undeclared(force_encoding(dimension)),
        Field::Derived(derived) => undeclared(derived.encoding(dimension)),
        Field::SizePart(part) => undeclared(part.encoding(dimension)),
        Field::Custom(id) => {
            let attribute = (attributes.iter())
                .find(|attribute| attribute.id == *id)
                .with_internal_context(|| format!("the attribute `{id}`"))?;
            undeclared(attribute.encoding(dimension)?)
        }
    }
}

/// A rule as its holder keeps it: what it declares, the same in every dimension - its interface
/// among it - and its code reflected in each, eagerly (`317-Dimension Generic.md`). A rule whose
/// code reflects in one dimension only (one naming a `Vector2`) is kept: a system of the other
/// refuses it.
#[derive(Clone, Debug)]
pub struct ParticleRule {
    source: ParticleRuleSource,
    /// Its `constraint`'s, the default for a rule of none; at most [`MAX_ITERATIONS`].
    pub constraint: ConstraintOptions,
    /// Positive and finite.
    pub min_rate: Option<FrequencyValue>,
    /// The pins of a UiNode placing it: its authored inputs, one naming a ValueType without its
    /// dimension following the dimension - which its UiNode's placement binds to its particle
    /// scene's - then a `drive_<role>` toggle per role it writes, in order.
    interface: Arc<Interface>,
    /// Shared with the instances placing it in a system of that dimension
    /// (`ParticleRuleInstance`).
    reflected: PerDimension<Result<Arc<ReflectedRule>>>,
}

impl ParticleRule {
    /// `source`, its declarations verified and its code reflected in each dimension: errs where
    /// what it declares is refused, or where its code reflects in neither dimension, with both
    /// dimensions' errors.
    pub fn new(source: ParticleRuleSource) -> Result<Self> {
        verify_declarations(&source)?;
        let constraint = (source.outputs.iter())
            .find_map(|output| match &output.options {
                RoleOptions::Constraint { options, .. } => Some(options.clone()),
                RoleOptions::Force { .. } | RoleOptions::Interact(_) | RoleOptions::None => None,
            })
            .unwrap_or_default();
        if let Some(iterations) = constraint.iterations
            && iterations.get() > MAX_ITERATIONS
        {
            return Err(user_error!(
                "the constraint asks for {iterations} iterations, above the {MAX_ITERATIONS} a step may run"
            )
            .fix("ask for fewer, or raise the system's minimum rate: smaller steps converge too"));
        }
        let min_rate = highest_min_rate(
            (source.outputs.iter()).filter_map(|output| output.options.min_rate()),
        );
        let inputs = source.inputs()?;
        verify_input_names(&inputs, &source.outputs)?;
        let PerDimension { two, three } =
            PerDimension::from_fn(|dimension| reflect_code_in(&source, &inputs, dimension));
        let slot_uses = match (&two, &three) {
            (Ok(two), Ok(three)) => (two.slot_uses.iter().zip(&three.slot_uses))
                .map(|(two, three)| two.union(three))
                .collect(),
            (Ok(reflected), Err(_)) | (Err(_), Ok(reflected)) => reflected.slot_uses.clone(),
            (Err(two), Err(three)) => {
                return Err(error_in_both_dimensions(
                    "its code compiles in neither 2D nor 3D",
                    two.clone(),
                    three.clone(),
                ));
            }
        };
        let written: Vec<Field> = written_fields(&source).collect();
        let interface = Interface {
            inputs: conditioned(&inputs, &slot_uses)
                .chain(drive_toggles(&written))
                .collect(),
            outputs: Vec::new(),
            functions: Vec::new(),
        };
        interface.verify()?;
        let reflected_in = |dimension: Dimension, reflection: Result<CodeReflection>| {
            let reflection = reflection.with_context(|| format!("in {}", dimension.label()))?;
            Ok(Arc::new(ReflectedRule {
                dimension,
                stages: reflection.stages,
                inputs: (interface.inputs.iter())
                    .map(|input| input.in_dimension(dimension))
                    .collect::<Result<_>>()?,
                attributes: reflection.attributes,
                neighbors: reflection.neighbors,
            }))
        };
        let reflected = PerDimension {
            two: reflected_in(Dimension::Two, two),
            three: reflected_in(Dimension::Three, three),
        };
        Ok(Self {
            source,
            constraint,
            min_rate,
            interface: Arc::new(interface),
            reflected,
        })
    }

    /// The pins of a UiNode placing it, in every dimension.
    pub fn interface(&self) -> &Arc<Interface> {
        &self.interface
    }

    /// Its code reflected in `dimension`: an error where it does not compile there.
    pub fn reflected_in(&self, dimension: Dimension) -> Result<&Arc<ReflectedRule>> {
        self.reflected[dimension].as_ref().map_err(Clone::clone)
    }

    /// Its output functions and helpers as written, which a kernel composes.
    pub fn wgsl(&self) -> &Arc<str> {
        &self.source.wgsl
    }

    /// What its code's imports resolve through, which a kernel composing it resolves them with.
    pub fn modules(&self) -> &SharedModuleResolver {
        &self.source.modules
    }

    /// Whether one of its outputs plays `role`.
    pub fn plays(&self, role: SimulationRole) -> bool {
        (self.source.outputs.iter()).any(|output| output.role == role)
    }

    /// Whether it spawns particles: it declares how many to emit (`emit_count`).
    pub fn is_spawner(&self) -> bool {
        self.plays(SimulationRole::EmitCount)
    }

    /// The fields its outputs write, as they declare them: those of a stage's output
    /// (`Stage::written_fields`).
    pub fn written_fields(&self) -> impl Iterator<Item = Field> {
        written_fields(&self.source)
    }
}

/// [`ParticleRule::written_fields`] of `source`.
fn written_fields(source: &ParticleRuleSource) -> impl Iterator<Item = Field> {
    (source.outputs.iter())
        .filter(|output| output.role.writes_members())
        .flat_map(|output| output.function.returned_members(output.role).into_owned())
        .filter_map(|member| Field::of_role(&member.role))
}

/// `source`'s code reflected in `dimension`, its `inputs` read as `dimension` reads them and its
/// code composed in it, its declarations verified first ([`ParticleRule::new`]). Errs naming the
/// lines of `source.wgsl`.
fn reflect_code_in(
    source: &ParticleRuleSource,
    inputs: &[InputSlot],
    dimension: Dimension,
) -> Result<CodeReflection> {
    let inputs = (inputs.iter())
        .map(|input| input.in_dimension(dimension))
        .collect::<Result<Vec<_>>>()?;
    let reflection = reflect_code(source, &inputs, dimension)?;
    verify_stage_set(&reflection.stages)?;
    Ok(reflection)
}

/// The stages of a rule, which some need others of: `spawn` and `ended` an `emit_count`, and
/// which may not write one field twice for its own births.
fn verify_stage_set(stages: &[Stage]) -> Result<()> {
    let defines = |kind| stages.iter().any(|stage: &Stage| stage.kind == kind);
    let written = |kind| -> Vec<Field> {
        (stages.iter())
            .find(|stage: &&Stage| stage.kind == kind)
            .map(|stage| stage.written_fields().cloned().collect())
            .unwrap_or_default()
    };
    let spawned = written(SimulationRole::Spawn);
    if let Some(both) = written(SimulationRole::Init)
        .iter()
        .find(|field| spawned.contains(field))
    {
        return Err(user_error!(
            "the Brick writes `{}` in both `spawn` and `init`, for its own births twice",
            both.name()
        )
        .fix("write it in one of them"));
    }
    if defines(SimulationRole::Spawn) && !defines(SimulationRole::EmitCount) {
        return Err(
            user_error!("the Brick has a `spawn` output but no `emit_count`").fix(
                "add an output playing `emit_count`, `fn emit_count() -> u32`: it says how many particles `spawn` writes",
            ),
        );
    }
    if defines(SimulationRole::Ended) && !defines(SimulationRole::EmitCount) {
        return Err(
            user_error!("the Brick has an `ended` output but no `emit_count`")
                .fix("remove `ended`: only a Brick creating particles ends"),
        );
    }
    Ok(())
}

/// What the Brick declares, checked before any code is read: each output's parameters and
/// members (`SimulationFunction::verify`), its minimum rate, one output per role, the attributes.
fn verify_declarations(source: &ParticleRuleSource) -> Result<()> {
    let ids = source.attributes.iter().map(|attribute| &attribute.id);
    if let Some(duplicate) = first_duplicate(ids) {
        return Err(
            user_error!("two attributes have the id `{duplicate}`").fix("rename one of them")
        );
    }
    for attribute in &source.attributes {
        let id = attribute.id.as_str();
        if ValueRole::from_name(id).is_ok() {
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
        let id = &output.id;
        let in_output = || format!("in the output `{id}`");
        output
            .function
            .verify(output.role)
            .with_context(in_output)?;
        if let Some(rate) = output.options.min_rate() {
            verify_rate(rate)
                .context("its minimum rate")
                .with_context(in_output)?;
        }
        for attribute in named_attributes(output) {
            if !(source.attributes.iter()).any(|declared| declared.id == attribute) {
                return Err(user_error!(
                    "it names the attribute `{attribute}`, which the Brick does not declare"
                )
                .fix("declare it among the Brick's attributes, with its type"))
                .with_context(in_output);
            }
        }
    }
    if let Some(duplicate) = first_duplicate(source.outputs.iter().map(|output| &output.id)) {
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
        (source.outputs.iter()).any(|output| named_attributes(output).contains(attribute))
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

/// The custom attributes `output`'s parameters read and its returned members write.
fn named_attributes(output: &RuleOutput) -> Vec<SlotId> {
    let returned = output.function.returned_members(output.role);
    let roles = (output.function.parameters.iter())
        .map(|parameter| &parameter.role)
        .chain(returned.iter().map(|member| &member.role));
    roles
        .filter_map(|role| match role {
            ValueRole::Attribute(attribute) => Some(attribute.clone()),
            ValueRole::Element(_) | ValueRole::Simulation(_) | ValueRole::Clock(_) => None,
        })
        .collect()
}

/// Each input's generated functions named apart from the rule's outputs, the words they would
/// clash with, and each other's.
fn verify_input_names(inputs: &[InputSlot], outputs: &[RuleOutput]) -> Result<()> {
    let built_in_names = built_in_names()?;
    let mut generated = Vec::new();
    for input in inputs {
        let id = input.contract.id.as_str();
        for name in slot_function_names(input) {
            let name = name.as_str();
            if outputs.iter().any(|output| output.id.as_str() == name) {
                return Err(user_error!(
                    "the input `{id}` is read through `{name}`, an output's function"
                )
                .fix("rename it: its generated function would clash with the output's"));
            }
            if built_in_names.iter().any(|built_in| built_in == name) {
                return Err(user_error!(
                    "the input `{id}` is read through `{name}`, a built-in function's name"
                )
                .fix("rename it: the rule's code calls the built-in through that name"));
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

/// What reflecting the code in one dimension found.
struct CodeReflection {
    stages: Vec<Stage>,
    /// Per authored input, in order.
    slot_uses: Vec<SlotUse>,
    attributes: Vec<CustomAttribute>,
    neighbors: Option<Neighbors>,
}

fn reflect_code(
    source: &ParticleRuleSource,
    inputs: &[InputSlot],
    dimension: Dimension,
) -> Result<CodeReflection> {
    // The inputs' functions after the code, so its lines stay the file's.
    let part_wgsl = format!("{}\n{}", source.wgsl, slot_functions_wgsl(inputs)?);
    // Composed as a kernel composes it.
    let (composer, part) = {
        let mut composer = WgslComposer::new(&rule_prelude_wgsl())?;
        let environment = CodeEnvironment::new(source.modules.clone(), Some(dimension));
        let part =
            (composer.add_part(&part_wgsl, &[], &environment)).context("in the wgsl block")?;
        (composer, part)
    };
    let module = composer.module();
    let reader = OutputReader {
        module,
        part: &part,
        text: &part_wgsl,
        dimension,
        attributes: &source.attributes,
    };
    let function_names: Vec<Vec<String>> = inputs.iter().map(slot_function_names).collect();
    let slot_functions: HashMap<Handle<Function>, usize> = (function_names.iter().enumerate())
        .flat_map(|(slot, names)| {
            (names.iter())
                .filter_map(|name| part.find_function(name))
                .map(move |function| (function.handle(), slot))
        })
        .collect();
    let interact = (source.outputs.iter()).find_map(|output| match &output.options {
        RoleOptions::Interact(reach) => Some((output, reach)),
        RoleOptions::Force { .. } | RoleOptions::Constraint { .. } | RoleOptions::None => None,
    });
    // A neighbour rule's `interact` reads its radius, which picks the neighbours whose results
    // are summed, whatever its code does with it.
    let radius = match interact {
        Some((_, reach)) => radius_input(reach, inputs)?,
        None => None,
    };
    let sum_type = match interact {
        Some((output, _)) => Some(sum_type_of_interact(output, &reader)?),
        None => None,
    };
    let mut stages = Vec::new();
    let mut slot_uses = vec![SlotUse::Unread; inputs.len()];
    for output in &source.outputs {
        let kind = output.role;
        let (handle, function, line) = reader.function(output)?;
        let mut stage = reader
            .stage(output, function, line, sum_type.map(|(ty, _)| ty))
            .with_context(|| format!("in the output `{}`", output.id))?;
        stage.reads = stage_reads(module, &part, function, inputs, &function_names);
        let mut reach = slots_reaching_result(module, &module.functions[handle], &slot_functions);
        if let (SimulationRole::Interact, Some(radius)) = (kind, radius) {
            stage.reads.insert(inputs[radius].contract.id.clone());
            for field in &mut reach.fields {
                field.insert(radius);
            }
        }
        record_slot_uses(&stage, &reach, &mut slot_uses);
        stages.push(stage);
    }
    stages.sort_by_key(|stage| stage.kind);
    let neighbors = match (interact, sum_type) {
        (Some((_, reach)), Some((sum_type, line))) => Some(Neighbors {
            reach: reach.clone(),
            sum: neighbor_sum(module, &part, sum_type, line)?,
            sum_taker: sum_taker(&stages, line)?,
        }),
        (None, _) | (_, None) => None,
    };
    let attributes = (source.attributes.iter())
        .map(|declaration| {
            Ok(CustomAttribute {
                id: declaration.id.clone(),
                public: declaration.public,
                encoding: declaration.encoding(dimension)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(CodeReflection {
        stages,
        slot_uses,
        attributes,
        neighbors,
    })
}

/// The struct the `interact` output `interact` returns, and its line.
fn sum_type_of_interact(
    interact: &RuleOutput,
    reader: &OutputReader,
) -> Result<(Handle<Type>, usize)> {
    let (_, function, line) = reader.function(interact)?;
    let result = (function.result.as_ref()).ok_or_else(|| {
        user_error!(
            "line {line}: `{}` returns nothing",
            function_label(function)
        )
        .fix("return a struct of numbers, summed over the neighbours")
    })?;
    Ok((result.ty, line))
}

/// The inputs `function` reads, itself or through a helper: those of whose `function_names`, the
/// functions reading each, it calls.
fn stage_reads(
    module: &Module,
    part: &PartNames,
    function: &Function,
    inputs: &[InputSlot],
    function_names: &[Vec<String>],
) -> HashSet<SlotId> {
    let called = called_functions(module, function);
    (inputs.iter().zip(function_names))
        .filter(|(_, names)| {
            (names.iter())
                .filter_map(|name| part.find_function(name))
                .any(|slot_function| called.contains(&slot_function.handle()))
        })
        .map(|(input, _)| input.contract.id.clone())
        .collect()
}

/// The index among `inputs` of the radius an `interact` reaching `reach` reads its neighbours
/// within, a run-time Number; `None` for one reading those it touches.
fn radius_input(reach: &NeighborReach, inputs: &[InputSlot]) -> Result<Option<usize>> {
    let NeighborReach::Radius(radius) = reach else {
        return Ok(None);
    };
    let (index, input) = (inputs.iter().enumerate())
        .find(|(_, input)| input.contract.id == *radius)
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
    Ok(Some(index))
}

/// The one stage taking the sum of what `interact`, at `line`, returns.
fn sum_taker(stages: &[Stage], line: usize) -> Result<SimulationRole> {
    let takers: Vec<SimulationRole> = (stages.iter())
        .filter(|stage| stage.parameters.contains(&StageParameter::NeighborSum))
        .map(|stage| stage.kind)
        .collect();
    match takers.as_slice() {
        [] => Err(
            user_error!("line {line}: no output takes the sum of what `interact` returns")
                .fix("take it in a parameter of the force or the constraint playing `interact`"),
        ),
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
    let (Some(name), TypeInner::Struct { members, .. }) = (
        part.written_type_name(sum_type),
        &module.types[sum_type].inner,
    ) else {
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
    if output.struct_name.is_none() {
        let [member] = output.members.as_slice() else {
            return Vec::new();
        };
        return literal(*value)
            .map(|number| vec![(member.field.clone(), number)])
            .unwrap_or_default();
    }
    let naga::Expression::Compose { components, ty } = &function.expressions[*value] else {
        return Vec::new();
    };
    let TypeInner::Struct { members, .. } = &module.types[*ty].inner else {
        return Vec::new();
    };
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

/// What a slot reaches, over the stages.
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
    /// Where either is used: `Unread` the least, `Always` the most.
    fn union(&self, other: &SlotUse) -> SlotUse {
        match (self, other) {
            (SlotUse::Always, _) | (_, SlotUse::Always) => SlotUse::Always,
            (SlotUse::Unread, other) | (other, SlotUse::Unread) => other.clone(),
            (SlotUse::Roles(roles), SlotUse::Roles(others)) => {
                SlotUse::Roles(roles.union(others).copied().collect())
            }
        }
    }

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
    for (index, slots) in reach.fields.iter().enumerate() {
        // A struct's members are ordered as the code declares them; one member is the value.
        let role = (stage.output.as_ref())
            .and_then(|output| match &output.struct_name {
                None => output.members.first(),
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
    attributes: &'a [DeclaredAttribute],
}

/// What a WGSL function names itself, for an error.
fn function_label(function: &Function) -> String {
    function.name.clone().unwrap_or_default()
}

impl<'a> OutputReader<'a> {
    /// The function computing `output`, and its line.
    fn function(&self, output: &RuleOutput) -> Result<(Handle<Function>, &'a Function, usize)> {
        let id = &output.id;
        let handle = self
            .part
            .find_function(id.as_str())
            .ok_or_else(|| {
                user_error!("the code declares no `fn {id}`, the output `{id}`'s").fix(format!(
                    "declare the function computing it as `fn {id}`, or give the output the `id` of its function"
                ))
            })?
            .handle();
        let line = line_of(self.module.functions.get_span(handle), self.text).unwrap_or(0);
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
        let id = &output.id;
        let parameters = self.parameters(output, function, line, sum_type)?;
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
            kind: output.role,
            function_name: id.to_string(),
            parameters,
            output: output_written,
            reads: HashSet::new(),
            constant_writes,
        })
    }

    /// What `output`'s function `function` at `line` takes, verified against what it declares,
    /// `sum_type` the struct its rule's `interact` returns.
    fn parameters(
        &self,
        output: &RuleOutput,
        function: &Function,
        line: usize,
        sum_type: Option<Handle<Type>>,
    ) -> Result<Vec<StageParameter>> {
        let id = &output.id;
        let declared = &output.function.parameters;
        let found: Vec<&str> = (function.arguments.iter())
            .map(|argument| {
                (argument.name.as_deref())
                    .and_then(|name| self.part.written_name_of(name))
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
                Some(&"rng") => {
                    error.fix("declare its random state among its parameters, playing `rng`")
                }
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
                (ValueRole::Simulation(SimulationValue::Rng), _) => {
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
                (ValueRole::Clock(ClockRole::FrameDelta), _) => {
                    self.verify_scalar(argument.ty, Scalar::F32, "an `f32`, in seconds")
                        .with_context(in_parameter)?;
                    StageParameter::StepDuration
                }
                (ValueRole::Simulation(SimulationValue::ParticleShape), _) => {
                    self.verify_scalar(argument.ty, Scalar::U32, "a `u32`")
                        .with_context(in_parameter)?;
                    StageParameter::ParticleShape
                }
                (ValueRole::Simulation(SimulationValue::Interact), _) => {
                    if Some(argument.ty) != sum_type {
                        return Err(user_error!("it is not what the `interact` output returns")
                            .fix("make it the struct `interact` returns"))
                        .with_context(in_parameter);
                    }
                    StageParameter::NeighborSum
                }
                (role, whose) => {
                    let field = Field::of_role(role)
                        .internal_context("a role of no field")
                        .with_context(in_parameter)?;
                    self.verify_type(argument.ty, &field, &parameter.encoding)
                        .with_context(in_parameter)?;
                    StageParameter::Field {
                        field,
                        of: whose,
                        encoding: parameter.encoding,
                    }
                }
            };
            parameters.push(read);
        }
        Ok(parameters)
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
                compose: declared.compose,
                encoding: declared.encoding,
            })
        };
        let returned = output.function.returned_members(output.role);
        let one = match &output.function.returns {
            Returns::Implied | Returns::One(_) => true,
            Returns::Members(_) => false,
        };
        if one {
            let [declared] = &*returned else {
                return Err(internal_error!(
                    "one member returned, not {}",
                    returned.len()
                ));
            };
            let written = member(declared)?;
            self.verify_type(result, &written.field, &written.encoding)
                .with_context(|| format!("line {line}: in what `fn {}` returns", output.id))?;
            return Ok(StageOutput {
                struct_name: None,
                members: vec![written],
            });
        }
        let (Some(struct_name), TypeInner::Struct { members, .. }) = (
            self.part.written_type_name(result),
            &self.module.types[result].inner,
        ) else {
            return Err(user_error!(
                "line {line}: `fn {}` returns no struct of its own, while its output declares several members",
                output.id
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

    /// Errs when `ty` is not of `scalar`, `what` a WGSL type of it.
    fn verify_scalar(&self, ty: Handle<Type>, scalar: Scalar, what: &str) -> Result<()> {
        if self.module.types[ty].inner == TypeInner::Scalar(scalar) {
            return Ok(());
        }
        Err(
            user_error!("it is a `{}`", self.module.types.type_to_string(ty))
                .fix(format!("make it {what}")),
        )
    }

    /// Errs when `ty` does not hold `field` as its code reads it, `declared` beside it.
    fn verify_type(
        &self,
        ty: Handle<Type>,
        field: &Field,
        declared: &DeclaredEncoding,
    ) -> Result<()> {
        let expected = code_encoding(field, declared, self.dimension, self.attributes)?;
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
}

/// The id of the compile-time toggle turning a rule's writes of `role` on and off.
pub fn drive_toggle_id(role: ElementRole) -> SlotId {
    SlotId::normalized_from(&format!("drive_{}", role.slot_id()))
}

/// A `drive_<role>` toggle per role one of `written` is driven by, in the roles' order: `size`'s
/// for its parts.
fn drive_toggles(written: &[Field]) -> Vec<InputSlot> {
    ElementRole::iter()
        .filter(|role| (written.iter()).any(|field| field.driven_by() == Some(*role)))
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
