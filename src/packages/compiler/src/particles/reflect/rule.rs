use super::code::{CodeReflection, SlotUse, reflect_code};
use super::reflected::{Field, ReflectedRule, Stage, StageMember};
use crate::particles::generated::rule_prelude_names;
use crate::particles::{
    ConstraintOptions, Dimension, MAX_ITERATIONS, ParticleRuleSource, RoleOptions, RuleOutput,
    highest_min_rate,
};
use crate::wgsl_composer::{CodeEnvironment, SharedModuleResolver};
use naga::keywords::wgsl::{BUILTIN_IDENTIFIER_SET, RESERVED_SET};
use runtime::operations::verify_rate;
use slots::prelude::{BoolValue, FrequencyValue, Value};
use slots::{
    AcceptedEncodings, Condition, EditingSpec, ElementRole, Encoding, InputSlot, InputSlotContract,
    Interface, LeafType, PerDimension, SimulationRole, SlotId, ValueRole, ValueType,
    error_in_both_dimensions,
};
use std::sync::Arc;
use strum::IntoEnumIterator;
use utils::{Result, ResultExt, first_duplicate, internal_error, unsupported_error, user_error};

/// What a rule declares, read from its source alone - its code neither composed nor validated,
/// so cheap enough for the UI thread: the roles it plays, what each writes and how it composes,
/// its toggles. Who writes what in a system, and so its conflicts, is decided from this alone,
/// before its code is reflected ([`ParticleRule::reflect`]; `319-Rule Reflection on a Task.md`).
#[derive(Clone, Debug)]
pub struct RuleDeclaration {
    source: ParticleRuleSource,
    /// Its `constraint`'s, the default for a rule of none; at most [`MAX_ITERATIONS`].
    pub constraint: ConstraintOptions,
    /// Positive and finite.
    pub min_rate: Option<FrequencyValue>,
    /// Its authored inputs, in every dimension.
    inputs: Vec<InputSlot>,
    /// A `drive_<role>` toggle per role it writes, in the roles' order.
    drive_toggles: Vec<InputSlot>,
    /// What each of its outputs writing members writes, by the role it plays.
    written: Vec<(SimulationRole, Vec<StageMember>)>,
}

impl RuleDeclaration {
    /// `source`'s declarations verified: errs where what it declares is refused.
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
        let written = (source.outputs.iter())
            .filter(|output| output.role.writes_members())
            .map(|output| {
                let members = (output.function.returned_members(output.role).iter())
                    .map(StageMember::declared)
                    .collect::<Result<Vec<StageMember>>>()?;
                Ok((output.role, members))
            })
            .collect::<Result<Vec<_>>>()?;
        let written_fields: Vec<Field> = (written.iter())
            .flat_map(|(_, members)| members.iter().map(|member| member.field.clone()))
            .collect();
        Ok(Self {
            drive_toggles: drive_toggles(&written_fields),
            source,
            constraint,
            min_rate,
            inputs,
            written,
        })
    }

    /// Its authored inputs, in every dimension, without the conditions its code puts on them
    /// (`ParticleRule::interface`).
    pub fn inputs(&self) -> &[InputSlot] {
        &self.inputs
    }

    /// How far from a particle's position its code calls its function input `input`, as it
    /// declares it; `None` where it declares nothing: at the position only.
    pub fn bounds(&self, input: &SlotId) -> Option<&slots::Bounds> {
        self.source.bounds(input.as_str())
    }

    /// One per role it writes, in the roles' order.
    pub fn drive_toggles(&self) -> &[InputSlot] {
        &self.drive_toggles
    }

    /// Its output functions and helpers as written, which a kernel composes.
    pub fn wgsl(&self) -> &Arc<str> {
        &self.source.wgsl
    }

    /// What its code's imports resolve through, which a kernel composing it resolves them with.
    pub fn modules(&self) -> &SharedModuleResolver {
        &self.source.modules
    }

    /// What a kernel composes its code in, in `dimension` (`ParticleRuleSource::environment`).
    pub(crate) fn environment(&self, dimension: Dimension) -> Result<CodeEnvironment> {
        self.source.environment(dimension)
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
    pub fn written_fields(&self) -> impl Iterator<Item = &Field> {
        (self.written.iter()).flat_map(|(_, members)| members.iter().map(|member| &member.field))
    }

    /// What its output playing `role` writes, as it declares it - its reflected stage writes the
    /// same, or its code does not reflect: none for a role it does not play, or whose function
    /// answers with a value of its own (`SimulationRole::writes_members`).
    pub fn written_members(&self, role: SimulationRole) -> &[StageMember] {
        (self.written.iter())
            .find(|(written_by, _)| *written_by == role)
            .map_or(&[], |(_, members)| members)
    }
}

/// A rule as its holder keeps it: what it declares, and its code reflected in each dimension,
/// eagerly (`317-Dimension Generic.md`) - its interface with it, since its code's use of its inputs
/// conditions them. A rule whose code reflects in one dimension only (one naming a `Vector2`) is
/// kept: a system of the other refuses it.
#[derive(Clone, Debug)]
pub struct ParticleRule {
    pub declaration: Arc<RuleDeclaration>,
    /// The pins of a UiNode placing it: its authored inputs, one naming a ValueType without its
    /// dimension following the dimension - which its UiNode's placement binds to its particle
    /// scene's - then its `drive_<role>` toggles.
    interface: Arc<Interface>,
    /// Shared with the instances placing it in a system of that dimension
    /// (`ParticleRuleInstance`).
    reflected: PerDimension<Result<Arc<ReflectedRule>>>,
}

impl ParticleRule {
    /// `source` declared ([`RuleDeclaration::new`]), then reflected ([`Self::reflect`]).
    pub fn new(source: ParticleRuleSource) -> Result<Self> {
        Self::reflect(Arc::new(RuleDeclaration::new(source)?))
    }

    /// The code of the rule `declaration` declares, reflected in each dimension: slow, naga
    /// validating it once per dimension, so never on a UI thread. Errs where its code reflects in
    /// neither dimension, with both dimensions' errors.
    pub fn reflect(declaration: Arc<RuleDeclaration>) -> Result<Self> {
        utils::debug_assert_off_ui_thread("reflecting a particle rule");
        let PerDimension { two, three } = PerDimension::from_fn(|dimension| {
            reflect_code_in(&declaration.source, &declaration.inputs, dimension)
        });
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
        let interface = Interface {
            inputs: conditioned(&declaration.inputs, &slot_uses)
                .chain(declaration.drive_toggles.iter().cloned())
                .collect(),
            outputs: Vec::new(),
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
            declaration,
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
}

/// `source`'s code reflected in `dimension`, its `inputs` read as `dimension` reads them and its
/// code composed in it, its declarations verified first ([`RuleDeclaration::new`]). Errs naming the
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

/// Each input, which its code reads through a function named like it, named apart from the
/// rule's outputs and the words that function would clash with. Two inputs of one name are
/// refused by `declared_input_slots`.
fn verify_input_names(inputs: &[InputSlot], outputs: &[RuleOutput]) -> Result<()> {
    let rule_prelude_names = rule_prelude_names()?;
    for input in inputs {
        let id = input.contract.id.as_str();
        if outputs.iter().any(|output| output.id.as_str() == id) {
            return Err(user_error!("the input `{id}` is named like an output")
                .fix("rename it: its code reads it through a function of its name"));
        }
        if rule_prelude_names.iter().any(|built_in| built_in == id) {
            return Err(
                user_error!("the input `{id}` is named like a built-in function")
                    .fix("rename it: the rule's code calls the built-in through that name"),
            );
        }
        if RESERVED_SET.contains(id) || BUILTIN_IDENTIFIER_SET.contains(id) {
            return Err(user_error!("the input `{id}` is named like a word of WGSL")
                .fix("rename it: its code reads it through a function of its name"));
        }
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
    compile_time_toggle(
        drive_toggle_id(role),
        format!("Drive {}", role.label()),
        None,
    )
}

/// A toggle compiled in, labelled `label` and described by `description`: a compile-time Bool,
/// on by default.
pub fn compile_time_toggle(id: SlotId, label: String, description: Option<String>) -> InputSlot {
    let mut contract = InputSlotContract::new(
        id,
        LeafType::single(ValueType::Bool),
        AcceptedEncodings::only(Encoding::Bool),
    );
    contract.compile_time = true;
    InputSlot::new(contract)
        .with_default(Value::Bool(BoolValue(true)), EditingSpec::default())
        .with_label(Some(label), description)
}

/// Whether the compile-time toggle `toggle` is off: its value `set` on the UiNode, else its
/// default.
pub fn toggle_is_off(toggle: &InputSlot, set: Option<&Value>) -> bool {
    matches!(
        // A toggle is the same in both dimensions.
        set.or(toggle.fields(Dimension::Two).default.as_ref()),
        Some(Value::Bool(BoolValue(false)))
    )
}
