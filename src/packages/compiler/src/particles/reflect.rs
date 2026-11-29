//! What a rule's WGSL declares: its stage functions, recognized by name, each reading the fields
//! of its input struct and writing those of its output struct, under the closed convention - a
//! field is a role, `force`, a derived attribute (`normalized_age`, `size`), a part of `size`
//! (`base_size`, `scale`), or one of the rule's custom attributes.

use super::generated::{
    RANDOM, built_in_names, rule_prelude_wgsl, slot_function_names, slot_functions_wgsl,
};
use super::taint::{StageReach, slots_reaching_result};
use super::{
    AttributeKey, DeclaredAttribute, Derived, Dimension, MAX_ITERATIONS, Need, ParticleRuleSource,
    ParticleShape, SizePart, attribute_encoding_of, attribute_wgsl_type, force_encoding,
    role_encoding, role_encoding_in_rule,
};
use crate::parse_wgsl::parse_validated_wgsl;
use crate::shader_interface::shader_layout_of;
use naga::common::wgsl::TypeContext;
use naga::keywords::wgsl::{BUILTIN_IDENTIFIER_SET, RESERVED_SET};
use naga::{Block, Function, Handle, Module, Scalar, ScalarKind, Span, Statement, Type, TypeInner};
use runtime::operations::verify_rate;
use serde::Deserialize;
use slots::prelude::{BoolValue, FrequencyValue, Value};
use slots::{
    Accepts, BoolWidth, Condition, EditingSpec, ElementRole, Encoding, InputSlot,
    InputSlotContract, Interface, SimpleType, SlotId, TypeKind,
};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use strum::IntoEnumIterator;
use utils::{
    OptionExt, Result, ResultExt, first_duplicate, internal_error, unsupported_error, user_error,
};

/// The field a rule's `force` stage writes its push into.
const FORCE_FIELD: &str = "force";

/// A rule's stages, declared in the order a step runs them: [`ReflectedRule::stages`] is sorted by
/// it.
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

    pub fn function_name(self) -> &'static str {
        match self {
            StageKind::EmitCount => "emit_count",
            StageKind::Ended => "ended",
            StageKind::Spawn => "spawn",
            StageKind::Init => "init",
            StageKind::Interact => "interact",
            StageKind::Force => "force",
            StageKind::Constrain => "constrain",
            StageKind::Evolve => "evolve",
            StageKind::Kill => "kill",
        }
    }

    fn of_function(name: &str) -> Option<Self> {
        StageKind::iter().find(|kind| kind.function_name() == name)
    }

    fn expected_signature(self) -> String {
        let name = self.function_name();
        match self {
            StageKind::EmitCount => format!("fn {name}() -> u32"),
            StageKind::Ended => format!("fn {name}() -> bool"),
            StageKind::Kill => format!("fn {name}(p: <input struct>) -> bool"),
            StageKind::Interact => format!(
                "fn {name}(p: <input struct>, other: <input struct>) -> <struct of numbers summed over the neighbours>"
            ),
            StageKind::Force | StageKind::Constrain => format!(
                "fn {name}(p: <input struct>) -> <output struct>, fn {name}() -> <output struct>, or fn {name}(p: <input struct>, neighbors: <the struct `interact` returns>) -> <output struct>"
            ),
            StageKind::Spawn | StageKind::Init | StageKind::Evolve => {
                format!(
                    "fn {name}(p: <input struct>) -> <output struct>, or fn {name}() -> <output struct>"
                )
            }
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
    /// The field every rule names `name`, its type aside: a role, `force`, a derived attribute or
    /// a part of `size`. `None` for any other name, a custom attribute's.
    pub fn built_in_named(name: &str) -> Option<Self> {
        // First: `size` is named like its role, a Table's column.
        if let Some(derived) = Derived::named(name) {
            return Some(Field::Derived(derived));
        }
        if let Some(part) = SizePart::named(name) {
            return Some(Field::SizePart(part));
        }
        if name == FORCE_FIELD {
            return Some(Field::Force);
        }
        ElementRole::named(name).map(Field::Role)
    }

    /// What a rule's struct names it.
    pub fn name(&self) -> SlotId {
        match self {
            Field::Role(role) => role.slot_id(),
            Field::Force => SlotId::normalized_from(FORCE_FIELD),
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

/// A stage's input or output struct, by the name its rule gave it (the entry point names it).
#[derive(Clone, PartialEq, Debug)]
pub struct StageStruct {
    pub name: String,
    pub fields: Vec<Field>,
}

/// What a neighbour rule reads of the other particles: those within its reach, each given with
/// the particle to its `interact`, whose results are summed for the one stage taking the sum.
#[derive(Clone, PartialEq, Debug)]
pub struct Neighbors {
    pub reach: NeighborReach,
    pub sum: NeighborSum,
    /// The stage taking the sum, as its second argument: `force`, or `constrain`, which then
    /// reads its neighbours where the step's integration put them.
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
    /// `None` for a stage taking no argument.
    pub input: Option<StageStruct>,
    /// `None` for `emit_count` and `kill`, which return a count and a verdict.
    pub output: Option<StageStruct>,
    /// It calls `random()`, itself or through a built-in or a helper: a kernel calling it seeds
    /// its stream first.
    pub draws_random: bool,
    /// The inputs it reads, itself or through a helper: those a kernel calling it takes.
    pub reads: HashSet<SlotId>,
    /// The fields of its output it writes a number known at compile time to, each with that
    /// number: those its only `return` gives a literal (Never Die's `lifetime`).
    pub constant_writes: Vec<(Field, f64)>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct CustomAttribute {
    pub id: SlotId,
    pub public: bool,
    /// Its encoding in each dimension the rule supports: a `Vec` attribute is a `vec2` in one and
    /// a `vec3` in the other.
    pub encodings: Vec<(Dimension, Encoding)>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct ReflectedRule {
    pub stages: Vec<Stage>,
    /// Its authored inputs, then a `drive_<role>` toggle per role it writes, in each dimension
    /// it compiles and type-checks in, at least one, in order: they differ only in the kind of an
    /// input following the dimension.
    pub interfaces: Vec<(Dimension, Vec<InputSlot>)>,
    pub attributes: Vec<CustomAttribute>,
    /// The roles it declares the encoding it reads and writes them in (`role_encoding_in_rule`).
    pub declared_roles: Vec<DeclaredAttribute>,
    /// The attributes it multiplies or adds to rather than sets.
    pub write_modes: HashMap<Field, WriteMode>,
    /// Its `constrain` must hold at the end of a step, so runs after the soft ones.
    pub hard: bool,
    /// Positive and finite.
    pub min_rate: Option<FrequencyValue>,
    /// At most [`MAX_ITERATIONS`], for a rule defining `constrain`
    /// (`ParticleRuleSource::iterations`).
    pub iterations: Option<NonZeroU32>,
    /// What it reads of its neighbours, for a rule that needs them.
    pub neighbors: Option<Neighbors>,
    /// Its code names `PARTICLE_SHAPE_IS_BOX`: a kernel composing it declares it.
    pub names_shape: bool,
    /// Its stage functions and helpers as written, which a kernel composes.
    pub wgsl: String,
}

/// How a rule's write composes with other rules' writes to the same attribute: one Set, then
/// every Multiply, then every Add.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum WriteMode {
    Set,
    Multiply,
    Add,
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

    /// Whether one of its stages calls a random built-in: a kernel calling it then reads the step
    /// index.
    pub fn draws_random(&self) -> bool {
        self.stages.iter().any(|stage| stage.draws_random)
    }

    /// The encoding it reads and writes `role` in, in `dimension` (`role_encoding_in_rule`).
    pub fn role_encoding_in_rule(
        &self,
        role: ElementRole,
        dimension: Dimension,
    ) -> Result<Encoding> {
        role_encoding_in_rule(role, dimension, &self.declared_roles)
    }

    pub fn write_mode(&self, field: &Field) -> WriteMode {
        self.write_modes
            .get(field)
            .copied()
            .unwrap_or(WriteMode::Set)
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
        match reflect_in_dimension(source, inputs, dimension) {
            Ok(reflection) => supported.push((dimension, reflection, inputs.clone())),
            Err(error) => last_error = Some(error),
        }
    }
    // Stages and fields are found by name, so every dimension finds the same ones.
    let Some((_, first, _)) = supported.first() else {
        return Err(last_error.unwrap_or_else(|| internal_error!("no dimension was tried")));
    };
    let stages = first.stages.clone();
    let neighbors = first.neighbors.clone();
    let names_shape = first.names_shape;
    let attributes = (source.attributes.iter())
        .filter(|declaration| declaration.role().is_none())
        .map(|declaration| custom_attribute(declaration, &supported))
        .collect::<Result<_>>()?;
    let declared_roles: Vec<DeclaredAttribute> = (source.attributes.iter())
        .filter(|declaration| declaration.role().is_some())
        .cloned()
        .collect();
    let names = |role: ElementRole| {
        (stages.iter())
            .flat_map(|stage| stage.input.iter().chain(&stage.output))
            .any(|fields| fields.fields.contains(&Field::Role(role)))
    };
    if let Some(unnamed) = (declared_roles.iter())
        .filter_map(DeclaredAttribute::role)
        .find(|role| !names(*role))
    {
        return Err(user_error!(
            "the rule declares the attribute `{}`, which no stage reads or writes",
            unnamed.slot_id()
        )
        .fix("remove it from its `attributes`"));
    }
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
    let write_modes = write_modes(source, &stages)?;
    let defines = |kind| stages.iter().any(|stage: &Stage| stage.kind == kind);
    let outputs = |kind| {
        (stages.iter())
            .find(|stage: &&Stage| stage.kind == kind)
            .and_then(|stage| stage.output.as_ref())
            .map(|output| output.fields.clone())
            .unwrap_or_default()
    };
    let spawned = outputs(StageKind::Spawn);
    if let Some(both) = outputs(StageKind::Init)
        .iter()
        .find(|field| spawned.contains(field))
    {
        return Err(user_error!(
            "the rule writes {both:?} in both `spawn` and `init`, for its own births twice"
        )
        .fix("write it in one of them"));
    }
    if defines(StageKind::Spawn) && !defines(StageKind::EmitCount) {
        return Err(user_error!("the rule defines `spawn` but not `emit_count`")
            .fix("add `fn emit_count() -> u32`: it says how many particles `spawn` writes"));
    }
    if defines(StageKind::Ended) && !defines(StageKind::EmitCount) {
        return Err(user_error!("the rule defines `ended` but not `emit_count`")
            .fix("remove `ended`: only a rule creating particles ends"));
    }
    if source.hard
        && !stages
            .iter()
            .any(|stage| stage.kind == StageKind::Constrain)
    {
        return Err(user_error!("the rule is `hard` but defines no `constrain`")
            .fix("remove `hard`: it orders constraints"));
    }
    if let Some(iterations) = source.iterations {
        if !defines(StageKind::Constrain) {
            return Err(
                user_error!("the rule asks for `iterations` but defines no `constrain`")
                    .fix("remove `iterations`: it repeats the constraints"),
            );
        }
        if iterations.get() > MAX_ITERATIONS {
            return Err(user_error!(
                "the rule asks for {iterations} iterations, above the {MAX_ITERATIONS} a step may run"
            )
            .fix("ask for fewer, or raise the system's minimum rate: smaller steps converge too"));
        }
    }
    Ok(ReflectedRule {
        stages,
        interfaces,
        attributes,
        declared_roles,
        write_modes,
        hard: source.hard,
        min_rate: source.min_rate.clone(),
        iterations: source.iterations,
        neighbors,
        names_shape,
        wgsl: source.wgsl.clone(),
    })
}

/// The `multiply` and `add` lists, each naming an attribute the rule writes, never `force` (which
/// always adds up), never in both.
fn write_modes(source: &ParticleRuleSource, stages: &[Stage]) -> Result<HashMap<Field, WriteMode>> {
    let written: Vec<&Field> = (stages.iter())
        .filter_map(|stage| stage.output.as_ref())
        .flat_map(|output| &output.fields)
        .collect();
    let mut write_modes = HashMap::new();
    for (ids, mode, key) in [
        (&source.multiply, WriteMode::Multiply, "multiply"),
        (&source.add, WriteMode::Add, "add"),
    ] {
        for id in ids {
            let field = (written.iter())
                .find(|field| field.name() == *id)
                .ok_or_else(|| {
                    user_error!("`{key}` names `{id}`, which the rule does not write")
                        .fix("name only attributes a stage returns")
                })?;
            if **field == Field::Force {
                return Err(
                    user_error!("`{key}` names `force`").fix("remove it: forces always add up")
                );
            }
            match write_modes.insert((*field).clone(), mode) {
                Some(earlier) if earlier == mode => {
                    return Err(user_error!("`{key}` names `{id}` twice"));
                }
                Some(_) => {
                    return Err(user_error!("`{id}` is both multiplied and added to")
                        .fix("keep it in one of `multiply` and `add`"));
                }
                None => {}
            }
        }
    }
    Ok(write_modes)
}

fn verify_declarations(source: &ParticleRuleSource) -> Result<()> {
    let ids = source.attributes.iter().map(|attribute| &attribute.id);
    if let Some(duplicate) = first_duplicate(ids) {
        return Err(
            user_error!("two attributes have the id `{duplicate}`").fix("rename one of them")
        );
    }
    for attribute in &source.attributes {
        let id = attribute.id.as_str();
        if attribute.role().is_some() {
            if attribute.public {
                return Err(user_error!("the role `{id}` is declared `public`")
                    .fix("remove `public`: a role is a column of the particle Table already"));
            }
            continue;
        }
        // TODO(Particles) a custom attribute of a kind with an encoding choice (a colour, an
        // angle), once a declaration names its kind: its WGSL type alone says none.
        if attribute.declares_an_encoding() {
            return Err(unsupported_error!(
                "the custom attribute `{id}` declares an encoding: a custom attribute holds numbers"
            )
            .fix("remove its `space`, `alpha` and `unit`"));
        }
        if Field::built_in_named(id).is_some() {
            return Err(
                user_error!("the attribute `{id}` is named like a built-in field").fix(
                    "rename it: a field of that name already means what every rule reads or writes by it",
                ),
            );
        }
    }
    if let Some(rate) = &source.min_rate {
        verify_rate(rate).context("its minimum rate")?;
    }
    Ok(())
}

/// Each input's generated functions named apart from the rule's stages, the words they would
/// clash with, and each other's.
fn verify_input_names(inputs: &[InputSlot], dimension: Dimension) -> Result<()> {
    let built_in_names = built_in_names(dimension)?;
    let mut generated = Vec::new();
    for input in inputs {
        let id = input.contract.id.as_str();
        for name in slot_function_names(input) {
            let name = name.as_str();
            if StageKind::of_function(name).is_some() {
                return Err(user_error!(
                    "the input `{id}` is read through `{name}`, a stage's name"
                )
                .fix("rename it: its generated function would clash with the stage's"));
            }
            if built_in_names.iter().any(|built_in| built_in == name) {
                return Err(user_error!(
                    "the input `{id}` is read through `{name}`, a built-in function's name"
                )
                .fix("rename it: a rule calls the built-in through that name"));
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
    attribute_encodings: HashMap<SlotId, Encoding>,
    /// Per authored input, in order.
    slot_uses: Vec<SlotUse>,
    neighbors: Option<Neighbors>,
    names_shape: bool,
}

fn reflect_in_dimension(
    source: &ParticleRuleSource,
    inputs: &[InputSlot],
    dimension: Dimension,
) -> Result<DimensionReflection> {
    verify_input_names(inputs, dimension)?;
    let slot_functions_wgsl = slot_functions_wgsl(inputs)?;
    let text_with = |shape| {
        format!(
            "{}\n{slot_functions_wgsl}{}",
            source.wgsl,
            rule_prelude_wgsl(dimension, shape)
        )
    };
    let text = text_with(Some(ParticleShape::default()));
    let (module, _) = parse_validated_wgsl(&text, "the rule")?;
    // Its code names the shape's constant if it compiles only where the constant is declared: a
    // name the shader compiler resolves, whatever the folding it does then.
    let names_shape = naga::front::wgsl::parse_str(&text_with(None)).is_err();
    let mut reader = StageReader {
        module: &module,
        text: &text,
        dimension,
        attributes: &source.attributes,
        attribute_encodings: HashMap::new(),
        interact_result: None,
        sum_takers: Vec::new(),
    };
    // A neighbour rule's `interact` reads its radius, which picks the neighbours whose results
    // are summed, whatever its code does with it.
    let radius = (source.needs.iter()).find_map(|need| match need {
        Need::Neighbors {
            reach: NeighborReach::Radius(radius),
        } => (inputs.iter()).position(|input| input.contract.id == *radius),
        Need::Neighbors {
            reach: NeighborReach::Touching,
        } => None,
    });
    let function_names: Vec<Vec<String>> = inputs.iter().map(slot_function_names).collect();
    let slot_functions: HashMap<Handle<Function>, usize> = (module.functions.iter())
        .filter_map(|(handle, function)| {
            let name = function.name.as_deref()?;
            let slot = (function_names.iter())
                .position(|names| names.iter().any(|candidate| candidate == name))?;
            Some((handle, slot))
        })
        .collect();
    let mut stages = Vec::new();
    let mut slot_uses = vec![SlotUse::Unread; inputs.len()];
    for (handle, function) in module.functions.iter() {
        let Some(kind) = function.name.as_deref().and_then(StageKind::of_function) else {
            continue;
        };
        let line = reader.line(module.functions.get_span(handle));
        let mut stage = reader.stage(kind, function, line)?;
        let called = called_functions(&module, function);
        let calls = |name: &str| {
            (called.iter()).any(|callee| module.functions[*callee].name.as_deref() == Some(name))
        };
        stage.draws_random = calls(RANDOM);
        stage.reads = (inputs.iter().zip(&function_names))
            .filter(|(_, names)| names.iter().any(|name| calls(name)))
            .map(|(input, _)| input.contract.id.clone())
            .collect();
        let mut reach = slots_reaching_result(&module, function, &slot_functions);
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
    let neighbors = neighbors_of(source, inputs, &reader)?;
    Ok(DimensionReflection {
        stages,
        attribute_encodings: reader.attribute_encodings,
        slot_uses,
        neighbors,
        names_shape,
    })
}

/// What a rule reads of its neighbours, from what its json5 block `needs`, its `interact` and the
/// stages taking its sum. A user error when they disagree.
fn neighbors_of(
    source: &ParticleRuleSource,
    inputs: &[InputSlot],
    reader: &StageReader,
) -> Result<Option<Neighbors>> {
    let reach = neighbor_reach(source, inputs)?;
    let interact = reader.interact_result;
    for (kind, ty, line) in &reader.sum_takers {
        if interact.map(|(sum, _)| sum) != Some(*ty) {
            return Err(user_error!(
                "line {line}: the second argument of `{}` is not what `interact` returns",
                kind.function_name()
            )
            .fix(kind.expected_signature()));
        }
    }
    let ((sum_type, line), reach) = match (interact, reach) {
        (None, None) => return Ok(None),
        (None, Some(_)) => {
            return Err(
                user_error!("the rule needs its neighbours but defines no `interact`")
                    .fix(StageKind::Interact.expected_signature()),
            );
        }
        (Some((_, line)), None) => {
            return Err(user_error!(
                "line {line}: the rule defines `interact` but needs no neighbours"
            )
            .fix(r#"add `needs: [{neighbors: {reach: {radius: "<the id of an input>"}}}]`, or `needs: [{neighbors: {reach: "touching"}}]`, to its json5 block"#));
        }
        (Some(interact), Some(reach)) => (interact, reach),
    };
    Ok(Some(Neighbors {
        reach,
        sum: neighbor_sum(reader.module, sum_type, line)?,
        sum_taker: sum_taker(reader, line)?,
    }))
}

/// How far the neighbours a rule's json5 block `needs` are - for a radius, a run-time Number
/// input it declares - or `None` for a rule needing no neighbours.
fn neighbor_reach(
    source: &ParticleRuleSource,
    inputs: &[InputSlot],
) -> Result<Option<NeighborReach>> {
    let reach = match source.needs.as_slice() {
        [] => return Ok(None),
        [Need::Neighbors { reach }] => reach,
        _ => {
            return Err(
                user_error!("the rule needs its neighbours twice").fix("keep one of its `needs`")
            );
        }
    };
    let NeighborReach::Radius(radius) = reach else {
        return Ok(Some(reach.clone()));
    };
    let input = (inputs.iter())
        .find(|input| input.contract.id == *radius)
        .ok_or_else(|| {
            user_error!(
                "its neighbours' radius is the input `{radius}`, which the rule does not declare"
            )
            .fix("name one of its inputs, a Number")
        })?;
    if input.contract.compile_time
        || input.contract.slot_type().single_kind() != Some(&TypeKind::Number)
    {
        return Err(
            user_error!("its neighbours' radius, the input `{radius}`, is no Number")
                .fix("name a Number input"),
        );
    }
    Ok(Some(NeighborReach::Radius(radius.clone())))
}

/// The one stage taking the sum of what `interact`, at `line`, returns.
fn sum_taker(reader: &StageReader, line: usize) -> Result<StageKind> {
    match reader.sum_takers.as_slice() {
        [] => Err(user_error!(
            "line {line}: no stage takes the sum of what `interact` returns"
        )
        .fix("take it as the second argument of `force` or `constrain`: fn force(p: ForceIn, neighbors: <its struct>) -> ForceOut")),
        [(kind, _, _)] => Ok(*kind),
        [_, (_, _, second), ..] => Err(user_error!(
            "line {second}: two stages take the sum of what `interact` returns"
        )
        .fix("take it in one of them")),
    }
}

/// The struct `sum_type` `interact` returns at `line`, each field of which is summed.
fn neighbor_sum(module: &Module, sum_type: Handle<Type>, line: usize) -> Result<NeighborSum> {
    let Type {
        name: Some(name),
        inner: TypeInner::Struct { members, .. },
    } = &module.types[sum_type]
    else {
        return Err(
            user_error!("line {line}: `interact` returns something other than a struct")
                .fix(StageKind::Interact.expected_signature()),
        );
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
        name: name.clone(),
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

/// The fields of `output`, `function`'s result, its only `return` gives a literal number, each
/// with that number.
fn constant_writes(function: &Function, output: &StageStruct) -> Vec<(Field, f64)> {
    let returns: Vec<Handle<naga::Expression>> = (function.body.iter())
        .filter_map(|statement| match statement {
            Statement::Return { value } => *value,
            _ => None,
        })
        .collect();
    let ([value], true) = (returns.as_slice(), function.body.iter().all(is_flat)) else {
        return Vec::new();
    };
    let naga::Expression::Compose { components, .. } = &function.expressions[*value] else {
        return Vec::new();
    };
    (output.fields.iter().zip(components))
        .filter_map(|(field, component)| {
            let number = match function.expressions[*component] {
                naga::Expression::Literal(naga::Literal::F32(number)) => f64::from(number),
                naga::Expression::Literal(naga::Literal::AbstractFloat(number)) => number,
                _ => return None,
            };
            Some((field.clone(), number))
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

/// Adds what `stage` gives each slot.
fn record_slot_uses(stage: &Stage, reach: &StageReach, slot_uses: &mut [SlotUse]) {
    for slot in &reach.stored_in_globals {
        if let Some(slot_use) = slot_uses.get_mut(*slot) {
            *slot_use = SlotUse::Always;
        }
    }
    for (index, slots) in reach.fields.iter().enumerate() {
        let role = (stage.output.as_ref())
            .and_then(|output| output.fields.get(index))
            .and_then(Field::driven_by);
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

/// Reads a module's stages, gathering the encodings its custom attributes have.
struct StageReader<'a> {
    module: &'a Module,
    text: &'a str,
    dimension: Dimension,
    attributes: &'a [DeclaredAttribute],
    attribute_encodings: HashMap<SlotId, Encoding>,
    /// The type `interact` returns, and its line.
    interact_result: Option<(Handle<Type>, usize)>,
    /// Each stage taking a neighbour sum, the type of that argument and its line.
    sum_takers: Vec<(StageKind, Handle<Type>, usize)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Input,
    Output,
}

impl StageReader<'_> {
    fn stage(&mut self, kind: StageKind, function: &Function, line: usize) -> Result<Stage> {
        let wrong_signature = || {
            user_error!(
                "line {line}: the stage `{}` has the wrong signature",
                kind.function_name()
            )
            .fix(kind.expected_signature())
        };
        let (argument, second) = match function.arguments.as_slice() {
            [] => (None, None),
            [argument] => (Some(argument.ty), None),
            [argument, second] => (Some(argument.ty), Some(second.ty)),
            _ => return Err(wrong_signature()),
        };
        let takes_two = matches!(
            kind,
            StageKind::Interact | StageKind::Force | StageKind::Constrain
        );
        if second.is_some() && !takes_two {
            return Err(wrong_signature());
        }
        let result = function.result.as_ref().map(|result| result.ty);
        let returns = |scalar: Scalar| {
            result.is_some_and(|ty| self.module.types[ty].inner == TypeInner::Scalar(scalar))
        };
        // A spawner's question: no input, no struct out.
        let no_argument_returning = |returned: Scalar| {
            if argument.is_none() && returns(returned) {
                Ok((None, None))
            } else {
                Err(wrong_signature())
            }
        };
        let (input, output) = match kind {
            StageKind::EmitCount => no_argument_returning(Scalar::U32)?,
            StageKind::Ended => no_argument_returning(Scalar::BOOL)?,
            StageKind::Kill => {
                let (Some(argument), true) = (argument, returns(Scalar::BOOL)) else {
                    return Err(wrong_signature());
                };
                (
                    Some(self.stage_struct(argument, kind, Side::Input, line)?),
                    None,
                )
            }
            StageKind::Interact => {
                // The particle and its neighbour, read alike; the sum's fields are no attribute.
                let (Some(argument), Some(other), Some(result)) = (argument, second, result) else {
                    return Err(wrong_signature());
                };
                if other != argument {
                    return Err(wrong_signature());
                }
                self.interact_result = Some((result, line));
                (
                    Some(self.stage_struct(argument, kind, Side::Input, line)?),
                    None,
                )
            }
            StageKind::Spawn
            | StageKind::Init
            | StageKind::Force
            | StageKind::Constrain
            | StageKind::Evolve => {
                let Some(result) = result else {
                    return Err(wrong_signature());
                };
                if let Some(sum) = second {
                    self.sum_takers.push((kind, sum, line));
                }
                let input = (argument)
                    .map(|argument| self.stage_struct(argument, kind, Side::Input, line))
                    .transpose()?;
                (
                    input,
                    Some(self.stage_struct(result, kind, Side::Output, line)?),
                )
            }
        };
        let constant_writes = (output.as_ref())
            .map(|output| constant_writes(function, output))
            .unwrap_or_default();
        Ok(Stage {
            kind,
            input,
            output,
            draws_random: false,
            reads: HashSet::new(),
            constant_writes,
        })
    }

    fn stage_struct(
        &mut self,
        ty: Handle<Type>,
        kind: StageKind,
        side: Side,
        function_line: usize,
    ) -> Result<StageStruct> {
        let Type { name, inner } = &self.module.types[ty];
        let (Some(name), TypeInner::Struct { members, .. }) = (name, inner) else {
            return Err(user_error!(
                "line {function_line}: the stage `{}` takes or returns something else than a struct",
                kind.function_name()
            )
            .fix(kind.expected_signature()));
        };
        let line = self.line(self.module.types.get_span(ty));
        let fields = members
            .iter()
            .map(|member| {
                let field_name =
                    (member.name.as_deref()).internal_context("a WGSL struct member has a name")?;
                self.field(field_name, member.ty, kind, side)
                    .with_context(|| {
                        format!("line {line}: in the field `{field_name}` of `{name}`")
                    })
            })
            .collect::<Result<_>>()?;
        Ok(StageStruct {
            name: name.clone(),
            fields,
        })
    }

    fn field(
        &mut self,
        name: &str,
        ty: Handle<Type>,
        kind: StageKind,
        side: Side,
    ) -> Result<Field> {
        let inner = &self.module.types[ty].inner;
        let found = attribute_encoding_of(inner);
        let found_wgsl = || self.module.types.type_to_string(ty);
        let verify_type = |expected: Encoding| -> Result<()> {
            if found.is_some() && found == shader_layout_of(&expected) {
                Ok(())
            } else {
                Err(user_error!("it is a `{}`", found_wgsl())
                    .fix(format!("make it a `{}`", attribute_wgsl_type(expected)?)))
            }
        };
        if let Some(built_in) = Field::built_in_named(name) {
            match &built_in {
                Field::Role(role) => {
                    if *role == ElementRole::Id && side == Side::Output {
                        return Err(user_error!("a rule writes a particle's `element_id`")
                            .fix("read it only: it identifies the particle for its whole life"));
                    }
                    verify_type(role_encoding(*role, self.dimension))?;
                    role_encoding_in_rule(*role, self.dimension, self.attributes)?;
                }
                Field::Force => {
                    if (kind, side) != (StageKind::Force, Side::Output) {
                        return Err(user_error!("only the stage `force` names `force`").fix(
                            "forces are summed over the rules, then integrated: read `velocity`",
                        ));
                    }
                    verify_type(force_encoding(self.dimension))?;
                }
                Field::Derived(derived) => {
                    if side == Side::Output {
                        return Err(
                            user_error!("a rule writes a particle's `{}`", derived.name())
                                .fix(derived.write_fix()),
                        );
                    }
                    verify_type(derived.encoding(self.dimension))?;
                }
                Field::SizePart(part) => verify_type(part.encoding(self.dimension))?,
                Field::Custom(_) => {
                    return Err(internal_error!(
                        "a custom attribute named like a built-in field"
                    ));
                }
            }
            return Ok(built_in);
        }
        let Some(attribute) =
            (self.attributes.iter()).find(|attribute| attribute.id.as_str() == name)
        else {
            return Err(
                user_error!("it is neither a role nor one of the rule's attributes")
                    .fix("declare it in the rule's `attributes`, or correct its spelling"),
            );
        };
        let Some(found) = found else {
            return Err(user_error!("the attribute is a `{}`", found_wgsl())
                .fix("make it an `f32`, an `i32`, a `u32` or a vector of `f32`"));
        };
        match self.attribute_encodings.insert(attribute.id.clone(), found) {
            Some(earlier) if earlier != found => Err(user_error!(
                "it is a `{}` here and a `{}` in another field",
                found_wgsl(),
                attribute_wgsl_type(earlier)?
            )
            .fix("give the attribute one type everywhere")),
            Some(_) | None => Ok(Field::Custom(attribute.id.clone())),
        }
    }

    fn line(&self, span: Span) -> usize {
        span.location(self.text).line_number as usize
    }
}

/// The id of the compile-time toggle turning a rule's writes of `role` on and off.
pub fn drive_toggle_id(role: ElementRole) -> SlotId {
    SlotId::normalized_from(&format!("drive_{}", role.slot_id()))
}

/// Its encoding in each supported dimension; errors when no stage names it, since its fields are
/// what give it a type.
fn custom_attribute(
    declaration: &DeclaredAttribute,
    supported: &[(Dimension, DimensionReflection, Vec<InputSlot>)],
) -> Result<CustomAttribute> {
    let encodings = supported
        .iter()
        .filter_map(|(dimension, reflection, _)| {
            Some((
                *dimension,
                *reflection.attribute_encodings.get(&declaration.id)?,
            ))
        })
        .collect::<Vec<_>>();
    if encodings.is_empty() {
        return Err(user_error!(
            "the attribute `{}` is no field of any stage",
            declaration.id
        )
        .fix("read or write it in a stage, or remove it"));
    }
    Ok(CustomAttribute {
        id: declaration.id.clone(),
        public: declaration.public,
        encodings,
    })
}

/// A `drive_<role>` toggle per role a stage writes, in the roles' order: `size`'s for its parts.
fn drive_toggles(stages: &[Stage]) -> Vec<InputSlot> {
    let written = |role: ElementRole| {
        stages.iter().any(|stage| {
            (stage.output.as_ref()).is_some_and(|output| {
                (output.fields.iter()).any(|field| field.driven_by() == Some(role))
            })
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
        SimpleType::single(TypeKind::Bool),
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
