//! The WGSL of a particle system's kernels, composed with [`WgslComposer`] from its rules and its
//! [`ParticleSystemPlan`]: a prelude declaring the dimension's aliases, the parameters uniform and
//! one storage buffer per stored attribute, one part per rule instance, and an entry point running
//! one particle per invocation.

use super::bindings::{Access, Bindings, connect_array, declare_elements};
use super::filter::{CONDITION, source_test};
use super::generated::{
    RandomSeed, RuleInputKind, built_in_functions_wgsl, parameter_stored_as, parameter_wgsl_type,
    random_seed_wgsl, slot_bound_functions_wgsl,
};
use super::grid::{
    GRID_BINDINGS, GRID_CELL_AROUND, GRID_CELL_OF, GRID_CELL_SIZE, GRID_HASH, GRID_RANGES,
    GRID_SLOTS, GRID_SORTED_POSITIONS, cell_count_around, grid_functions_wgsl,
};
use super::shape::shape_declaration_wgsl;
use super::system_plan::{attribute_key, sorted, source_hash, stage_written_fields};
use super::{
    AttributeKey, Birth, Composition, Derived, Dimension, Field, GridKind, GridPlan, Mode,
    NeighborReach, ParticleSystemPlan, RuleInstance, SpawnSource, Stage, StageKind, StageStruct,
    Storage, SystemSource, WriteMode, Writer, attribute_wgsl_type, force_encoding, role_encoding,
};
use crate::gpu_helpers::{DtnAllInOneComputePass, TextureReads, UniformFields};
use crate::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use crate::wgsl_composer::{PartNames, WgslComposer, WrittenNames};
use runtime::UiNodePath;
use runtime::gpu::texel_conversion::{
    TexelConversion, encoding_conversion_wgsl, wgsl_angle_converted,
};
use runtime::operations::prelude::DtyCount;
use slots::{Accepts, ColorLosses, ElementRole, Encoding, InputSlot, SlotId};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU32;
use strum::IntoEnumIterator;
use utils::{OptionExt, Result, ResultExt, internal_error};

mod pool;
pub use pool::*;

/// The `parameters` uniform's field of the step index, which a kernel calling a stage drawing
/// random numbers seeds their streams with: it never repeats, so they draw anew each step.
pub const STEP: &str = "step";
/// The `parameters` uniform's field of the placement of the particle scene
/// (`InheritedRole::Placement`), which a kernel calling a stage drawing random numbers seeds their
/// streams with too: two placements of one scene draw apart.
pub const PLACEMENT: &str = "placement";
/// The count of a fixed population's particles its seeding and update kernels bind, which bounds
/// their invocations.
pub const ROW_COUNT: &str = "row_count";

/// A kernel's WGSL and what its bindings stand for, each by the name its WGSL gives it - a pin of
/// the pass dispatching it - which naga's writer may have changed (a user's id ending in a digit).
pub struct Kernel {
    pub wgsl: String,
    /// What it binds of the rules' inputs, one per input the stages it calls read: a field of the
    /// `parameters` uniform, after the step's own (`dt`, [`STEP`], [`PLACEMENT`]), or a texture.
    pub bound_inputs: Vec<BoundInput>,
    /// The storage buffer of each stored attribute.
    pub attribute_bindings: Vec<(AttributeKey, String)>,
    /// The grid's copy, in its order, of each attribute a kernel traversing it reads of a
    /// neighbour (`GridPlan::reads`).
    pub neighbor_bindings: Vec<(AttributeKey, String)>,
    /// The fresh copy, in the grid's order, of each attribute neighbours read that a pass of the
    /// constraints before the last writes, for the next pass to read
    /// (`UpdatePart::IntermediateConstraints`).
    pub next_neighbor_bindings: Vec<(AttributeKey, String)>,
    /// The Table's columns a seeding or a spawning kernel reads, each by the attribute it gives
    /// its particles.
    pub column_bindings: Vec<(AttributeKey, String)>,
    /// The encoding of each of its attributes' arrays - stored, a neighbour's, its next copy -
    /// which a pass dispatching it declares (`declare_elements`).
    pub elements: Vec<(String, Encoding)>,
}

/// What a kernel binds of the input `slot` of the rule placed by `rule`: a field of the
/// `parameters` uniform for a value, a texture for an image.
#[derive(Clone, PartialEq, Debug)]
pub struct BoundInput {
    /// The name of the uniform field, or of the texture binding.
    pub name: String,
    pub rule: UiNodePath,
    pub slot: SlotId,
    pub binding: InputBinding,
}

/// How a kernel binds an input, as its kind says (`RuleInputKind`).
#[derive(Clone, PartialEq, Debug)]
pub enum InputBinding {
    /// A field of the `parameters` uniform.
    Uniform {
        /// What the field stores, when its WGSL type alone does not say it: a Bool's `u32`, a
        /// Color's `vec4<f32>` (`UniformFields::declare_uniform_field`).
        stored_as: Option<Encoding>,
    },
    /// Read as what its input accepts.
    Texture { accepts: Accepts },
}

impl BoundInput {
    /// Declares what the field stores on the pass `pass` dispatching its kernel, when its WGSL
    /// type alone does not say it, then connects its pin to `value`.
    pub fn connect(
        &self,
        pass: &mut DtnAllInOneComputePass,
        value: OutputPin<TypedAtConstruction>,
    ) -> Result<()> {
        if let InputBinding::Uniform {
            stored_as: Some(encoding),
        } = self.binding
        {
            pass.declare_uniform_field(&self.name, encoding, None)?;
        }
        pass.input_pin(&self.name)?.connect(value)
    }
}

impl Kernel {
    /// A pass dispatching it, labelled `label`, reading each image its rules sample as they
    /// accept it. Its pins are left to connect.
    pub fn unwired_pass(&self, label: &str) -> Result<DtnAllInOneComputePass> {
        let reads = (self.bound_inputs.iter())
            .filter_map(|input| match &input.binding {
                InputBinding::Texture { accepts } => Some((input.name.clone(), accepts.clone())),
                InputBinding::Uniform { .. } => None,
            })
            .collect();
        let mut pass = DtnAllInOneComputePass::new(&self.wgsl, TextureReads::ByName(reads))
            .with_internal_context(|| format!("the {label} kernel:\n{}", self.wgsl))?;
        pass.label = Some(label.to_owned());
        declare_elements(
            &mut pass,
            (self.elements.iter()).map(|(name, element)| (name.as_str(), *element)),
        )?;
        Ok(pass)
    }

    /// Connects its storage array `name` on `pass` to the column `buffer`, in the encoding it
    /// declares the array holds (`elements`) - or as numbers, for a column of them playing a role
    /// a number stands for (`connect_array`).
    pub fn connect_array(
        &self,
        pass: &mut DtnAllInOneComputePass,
        name: &str,
        buffer: OutputPin<TypedAtConstruction>,
    ) -> Result<()> {
        match (self.elements.iter()).find(|(candidate, _)| candidate == name) {
            Some((_, element)) => connect_array(pass, name, *element, buffer),
            None => pass.input_pin(name)?.connect(buffer),
        }
    }

    /// [`Self::unwired_pass`] of a kernel stepping or seeding a fixed population's particles, one
    /// per invocation, its dispatch and its [`ROW_COUNT`] binding wired to `row_count`.
    pub fn population_pass(
        &self,
        label: &str,
        row_count: OutputPin<DtyCount>,
    ) -> Result<DtnAllInOneComputePass> {
        let mut pass = self.unwired_pass(label)?;
        // The dispatch covers the capacity; the kernel stops at the count, known only on the GPU
        // for a GPU-counted Table.
        pass.invocation_count_x.connect(row_count);
        pass.input_pin(ROW_COUNT)?.connect(row_count)?;
        Ok(pass)
    }
}

/// A part of a step's update, each a kernel of its own: the whole update in one, or for a system
/// whose constraints read their neighbours, cut after the integration (`GridPlan`). Each stores
/// what it changed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UpdatePart {
    /// Every rule's forces summed, the integration, the constraints in order - looped as many
    /// times as the system iterates them - then `evolve`, each attribute's writes composed as the
    /// plan says. A pool's then kills.
    Whole,
    /// The forces and the integration: the positions the constraint grid is built on.
    Prediction,
    /// A pass of the constraints before the last, over the particles in the grid's order: it
    /// reads its neighbours from the grid's copies as the previous pass left them, and writes what
    /// it changed of them into fresh copies for the next pass (`Kernel::next_neighbor_bindings`),
    /// so every pass reads every neighbour as one state (Jacobi), whatever order the particles run
    /// in.
    IntermediateConstraints,
    /// The last pass of the constraints, then `evolve`, then a pool's kills.
    LastConstraints,
}

impl UpdatePart {
    /// The label of a pass dispatching its kernel.
    pub fn label(self) -> &'static str {
        match self {
            UpdatePart::Whole => "particle update",
            UpdatePart::Prediction => "particle prediction",
            UpdatePart::IntermediateConstraints | UpdatePart::LastConstraints => {
                "particle constraints"
            }
        }
    }

    /// Whether it comes after the cut: it runs over the particles in the order of the constraint
    /// grid, rather than their rows or a pool's alive list, each invocation writing the copies at
    /// its index in it.
    pub(super) fn is_after_the_cut(self) -> bool {
        match self {
            UpdatePart::Whole | UpdatePart::Prediction => false,
            UpdatePart::IntermediateConstraints | UpdatePart::LastConstraints => true,
        }
    }

    /// Whether it runs the forces and the integration.
    fn predicts(self) -> bool {
        !self.is_after_the_cut()
    }

    /// Whether it runs the constraints.
    fn constrains(self) -> bool {
        match self {
            UpdatePart::Whole
            | UpdatePart::IntermediateConstraints
            | UpdatePart::LastConstraints => true,
            UpdatePart::Prediction => false,
        }
    }

    /// Whether it ends the step's update: it evolves, and a pool's kills and lists its survivors.
    pub fn ends_the_update(self) -> bool {
        match self {
            UpdatePart::Whole | UpdatePart::LastConstraints => true,
            UpdatePart::Prediction | UpdatePart::IntermediateConstraints => false,
        }
    }

    /// The grid it traverses, if `plan` builds it: the forces' before the cut, the constraints'
    /// after it.
    pub fn grid(self, plan: &ParticleSystemPlan) -> Option<(GridKind, &GridPlan)> {
        let kind = if self.is_after_the_cut() {
            GridKind::Constraint
        } else {
            GridKind::Force
        };
        Some((kind, plan.grids.get(kind).as_ref()?))
    }
}

/// The kernels of a step's update (`UpdatePart`).
#[expect(
    clippy::large_enum_variant,
    reason = "made once per compile and only borrowed after: its size costs nothing"
)]
pub enum UpdateKernels {
    Whole(Kernel),
    Cut {
        prediction: Kernel,
        /// The kernel of the passes before the last, and how many there are: one fewer than the
        /// system's iterations.
        intermediate_constraints: Option<(Kernel, NonZeroU32)>,
        last_constraints: Kernel,
    },
}

impl UpdateKernels {
    /// The kernel of the first pass. Every pass binds the same attributes.
    pub fn first(&self) -> &Kernel {
        match self {
            UpdateKernels::Whole(whole) => whole,
            UpdateKernels::Cut { prediction, .. } => prediction,
        }
    }

    /// The kernels a step dispatches, in order, each with its part.
    pub fn passes(&self) -> Vec<(UpdatePart, &Kernel)> {
        match self {
            UpdateKernels::Whole(whole) => vec![(UpdatePart::Whole, whole)],
            UpdateKernels::Cut {
                prediction,
                intermediate_constraints,
                last_constraints,
            } => {
                let mut passes = vec![(UpdatePart::Prediction, prediction)];
                if let Some((kernel, count)) = intermediate_constraints {
                    passes.extend(
                        (0..count.get()).map(|_| (UpdatePart::IntermediateConstraints, kernel)),
                    );
                }
                passes.push((UpdatePart::LastConstraints, last_constraints));
                passes
            }
        }
    }
}

/// The kernels updating the particles each step: one, or cut after the integration for a system
/// whose constraints read their neighbours.
pub fn update_kernels(source: &SystemSource, plan: &ParticleSystemPlan) -> Result<UpdateKernels> {
    if plan.grids.constraint.is_none() {
        return Ok(UpdateKernels::Whole(update_kernel(
            source,
            plan,
            UpdatePart::Whole,
        )?));
    }
    let intermediate_constraints = match NonZeroU32::new(plan.iterations.get() - 1) {
        Some(count) => Some((
            update_kernel(source, plan, UpdatePart::IntermediateConstraints)?,
            count,
        )),
        None => None,
    };
    Ok(UpdateKernels::Cut {
        prediction: update_kernel(source, plan, UpdatePart::Prediction)?,
        intermediate_constraints,
        last_constraints: update_kernel(source, plan, UpdatePart::LastConstraints)?,
    })
}

/// The kernel of the update's `part`, a fixed population's or a pool's.
fn update_kernel(
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    part: UpdatePart,
) -> Result<Kernel> {
    let called = update_stages(plan, part).collect();
    match plan.mode {
        Mode::Fixed => compose_kernel(source, plan, Purpose::Update(part), &called, |entry| {
            entry.update_wgsl(part)
        }),
        Mode::Pool => pool_update_kernel(source, plan, part, called),
    }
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
    let columns = population_columns(source, birth)?;
    let called = stages(&birth.init_order, StageKind::Init).collect();
    compose_kernel(
        source,
        plan,
        Purpose::Seed {
            from_columns: columns,
            attribute,
        },
        &called,
        |entry| entry.seed_wgsl(birth, attribute),
    )
}

/// The attributes the population's columns a seeding kernel reads seed, in order: its
/// `column_bindings`.
pub fn population_columns<'a>(
    source: &'a SystemSource,
    birth: &Birth,
) -> Result<&'a [AttributeKey]> {
    (source.populations.iter())
        .find(|population| matches!(&birth.source, SpawnSource::Population(id) if *id == population.id))
        .map(|population| population.seeded.as_slice())
        .internal_context("seeding the particles of a population the system does not have")
}

/// The births of a fixed population's particles.
pub fn population_birth(plan: &ParticleSystemPlan) -> Result<&Birth> {
    (plan.births.iter())
        .find(|birth| matches!(birth.source, SpawnSource::Population(_)))
        .internal_context("seeding a particle system with no population")
}

/// The stages a kernel calls, each by the rule placing it - those its rule does not define
/// included, which it calls none of.
pub(super) type CalledStages = HashSet<(UiNodePath, StageKind)>;

/// The stage `kind` of each rule of `ids`.
pub(super) fn stages(
    ids: &[UiNodePath],
    kind: StageKind,
) -> impl Iterator<Item = (UiNodePath, StageKind)> + '_ {
    ids.iter().map(move |id| (id.clone(), kind))
}

/// The stages the update's `part` calls, of the neighbour rules' `interact`, the forces, the
/// constraints and `evolve`.
pub(super) fn update_stages(
    plan: &ParticleSystemPlan,
    part: UpdatePart,
) -> impl Iterator<Item = (UiNodePath, StageKind)> + '_ {
    fn only_if(runs: bool, rules: &[UiNodePath]) -> &[UiNodePath] {
        if runs { rules } else { &[] }
    }
    let neighbor_rules = part.grid(plan).map_or(&[][..], |(_, grid)| &grid.rules);
    let forces = only_if(part.predicts(), &plan.forces);
    let constraints = only_if(part.constrains(), &plan.constraints);
    let evolve_order = only_if(part.ends_the_update(), &plan.evolve_order);
    stages(neighbor_rules, StageKind::Interact)
        .chain(stages(forces, StageKind::Force))
        .chain(stages(constraints, StageKind::Constrain))
        .chain(stages(evolve_order, StageKind::Evolve))
}

/// The stages of `rule` in `called`, among those it defines.
fn called_stages<'a>(
    rule: &'a RuleInstance,
    called: &'a CalledStages,
) -> impl Iterator<Item = &'a Stage> + 'a {
    (called.iter())
        .filter(move |(id, _)| *id == rule.id)
        .filter_map(move |(_, kind)| rule.rule.stage(*kind))
}

fn is_called(rule: &RuleInstance, called: &CalledStages) -> bool {
    called.iter().any(|(id, _)| *id == rule.id)
}

/// How the kernels name the run-time input `slot` of the rule of index `rule_index` among the
/// system's rules sorted by id: apart from the other rules' inputs.
pub(super) fn rule_input_name(rule_index: usize, slot: &SlotId) -> String {
    format!("rule{rule_index}_{slot}")
}

/// Binds the run-time value `input` of the rule placed by `rule`, of index `rule_index`, to a
/// field of the `parameters` uniform, which it declares in `fields`.
pub(super) fn uniform_input(
    rule_index: usize,
    rule: &UiNodePath,
    input: &InputSlot,
    fields: &mut String,
) -> Result<BoundInput> {
    let name = rule_input_name(rule_index, &input.contract.id);
    *fields += &format!("    {name}: {},\n", parameter_wgsl_type(input)?);
    Ok(BoundInput {
        name,
        rule: rule.clone(),
        slot: input.contract.id.clone(),
        binding: InputBinding::Uniform {
            stored_as: parameter_stored_as(input)?,
        },
    })
}

/// The struct of the `parameters` uniform of `fields`, which it declares in `bindings`; nothing
/// for no field, since a struct needs a member.
pub(super) fn parameters_wgsl(fields: &str, bindings: &mut Bindings) -> String {
    if fields.is_empty() {
        return String::new();
    }
    bindings.uniform("parameters", PARAMETERS_STRUCT);
    format!("struct {PARAMETERS_STRUCT} {{\n{fields}}}\n")
}

/// The kernel of `purpose`, whose entry point `entry_wgsl` writes. It composes only the rules in
/// `called`, binding only the inputs those stages read, but each rule keeps its index among all the
/// system's rules, so its inputs and custom attributes are named alike in every kernel.
fn compose_kernel(
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    purpose: Purpose,
    called: &CalledStages,
    entry_wgsl: impl FnOnce(&Entry) -> Result<String>,
) -> Result<Kernel> {
    let rules = sorted(&source.rules);
    let interface = kernel_interface(source, plan, &rules, called, purpose)?;
    let mut composer = WgslComposer::new(&interface.prelude)?;
    let mut parts = HashMap::new();
    let mut conditions = HashMap::new();
    for (index, rule) in rules.iter().enumerate() {
        if !is_called(rule, called) {
            continue;
        }
        let inputs = run_time_inputs(rule, source.dimension)?;
        let slot_functions = slot_bound_functions_wgsl(&inputs, |input| {
            let slot = &input.contract.id;
            (interface.bound_inputs.iter())
                .any(|parameter| parameter.rule == rule.id && parameter.slot == *slot)
                .then(|| rule_input_name(index, slot))
        })?;
        let part = composer.add_part(&format!("{}\n{slot_functions}", rule.rule.wgsl))?;
        parts.insert(rule.id.clone(), (index, part));
        let filters_a_called_stage =
            (called_stages(rule, called)).any(|stage| stage.kind.is_filtered());
        if filters_a_called_stage
            && let Some(condition) =
                (rule.filter).condition_wgsl(&plan.copied_columns(), source.dimension)?
        {
            conditions.insert(rule.id.clone(), composer.add_part(&condition)?);
        }
    }
    let element_id = local_name(&AttributeKey::Role(ElementRole::Id), &rules)?;
    let (element_id, step) = match purpose {
        Purpose::Update(_) | Purpose::PoolUpdate(_) | Purpose::Spawn { .. } => {
            (element_id, format!("parameters.{STEP}"))
        }
        // No particle: its stream is the step's alone.
        Purpose::Emit => ("0u".to_owned(), format!("parameters.{STEP}")),
        // Outside any step: a particle draws what it would draw at its birth, whenever its
        // population is seeded again.
        Purpose::Seed { .. } => (element_id, "0u".to_owned()),
    };
    let random_seed = RandomSeed {
        element_id,
        step,
        placement: format!("parameters.{PLACEMENT}"),
    };
    let composed = composer.finish(|written| {
        entry_wgsl(&Entry {
            dimension: source.dimension,
            random_seed: &random_seed,
            plan,
            rules: &rules,
            parts: &parts,
            conditions: &conditions,
            written,
            attribute_bindings: &interface.attribute_bindings,
            neighbor_bindings: &interface.neighbor_bindings,
            next_neighbor_bindings: &interface.next_neighbor_bindings,
            column_bindings: &interface.column_bindings,
        })
    })?;
    // Named as the shader names them, which a user's id ending in a digit renames.
    let as_written = |bindings: Vec<(AttributeKey, String)>| -> Result<_> {
        (bindings.into_iter())
            .map(|(key, name)| Ok((key, composed.binding(&name)?.to_owned())))
            .collect::<Result<Vec<_>>>()
    };
    let attribute_bindings = as_written(interface.attribute_bindings)?;
    let neighbor_bindings = as_written(interface.neighbor_bindings)?;
    let next_neighbor_bindings = as_written(interface.next_neighbor_bindings)?;
    let column_bindings = as_written(interface.column_bindings)?;
    let elements =
        (attribute_bindings.iter())
            .chain(&neighbor_bindings)
            .chain(&next_neighbor_bindings)
            .map(|(key, name)| Ok((name.clone(), plan.attribute(key)?.encoding)))
            .chain((column_bindings.iter()).map(|(key, name)| {
                Ok((name.clone(), column_encoding(key, plan, source.dimension)?))
            }))
            .collect::<Result<_>>()?;
    let bound_inputs = (interface.bound_inputs.into_iter())
        .map(|input| {
            let name = match input.binding {
                InputBinding::Uniform { .. } => composed.member(PARAMETERS_STRUCT, &input.name)?,
                InputBinding::Texture { .. } => composed.binding(&input.name)?,
            };
            Ok(BoundInput {
                name: name.to_owned(),
                ..input
            })
        })
        .collect::<Result<_>>()?;
    Ok(Kernel {
        wgsl: composed.wgsl,
        bound_inputs,
        attribute_bindings,
        neighbor_bindings,
        next_neighbor_bindings,
        column_bindings,
        elements,
    })
}

/// The struct of the `parameters` uniform.
const PARAMETERS_STRUCT: &str = "Parameters";

/// The inputs a rule reads at run time in `dimension`: its compile-time toggles shape the code
/// instead.
pub(super) fn run_time_inputs<'a>(
    rule: &'a RuleInstance,
    dimension: Dimension,
) -> Result<Vec<&'a InputSlot>> {
    let inputs = (rule.rule.inputs(dimension)).with_internal_context(|| {
        format!("a rule planned in {dimension:?} does not compile in it")
    })?;
    Ok((inputs.iter())
        .filter(|input| !input.contract.compile_time)
        .collect())
}

/// The prelude, declaring every binding of the kernel, and what each stands for.
fn kernel_interface(
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    rules: &[&RuleInstance],
    called: &CalledStages,
    purpose: Purpose,
) -> Result<KernelInterface> {
    let mut wgsl = source.dimension.aliases_wgsl().to_owned();
    // Only where a rule names it, so that the other kernels stay as they are whatever the shape.
    if (rules.iter()).any(|rule| is_called(rule, called) && rule.rule.names_shape) {
        wgsl += &shape_declaration_wgsl(source.shape);
    }
    let mut bound_inputs = Vec::new();
    // A seeding kernel runs once, outside any step: no time passes.
    let (mut fields, dt) = match purpose {
        Purpose::Update(_) | Purpose::PoolUpdate(_) | Purpose::Spawn { .. } => {
            (String::from("    dt: f32,\n"), "parameters.dt")
        }
        Purpose::Emit => (
            format!(
                "    dt: f32,\n    {GROWN_BY}: u32,\n    {FRAME_START}: u32,\n    {BIRTHS_PRESIZED}: u32,\n"
            ),
            "parameters.dt",
        ),
        Purpose::Seed { .. } => (String::new(), "0.0"),
    };
    wgsl += &built_in_functions_wgsl(dt, source.dimension);
    // What converts an attribute between its storage and a rule's view of it (`converted_wgsl`).
    wgsl += &encoding_conversion_wgsl();
    let part = purpose.update_part();
    let traversed = part.and_then(|part| part.grid(plan));
    if traversed.is_some() {
        wgsl += &grid_functions_wgsl(source.dimension);
    }
    let draws_random =
        (rules.iter()).any(|rule| called_stages(rule, called).any(|stage| stage.draws_random));
    if draws_random {
        // A seeding kernel runs outside any step: its streams are seeded with none.
        if !matches!(purpose, Purpose::Seed { .. }) {
            fields += &format!("    {STEP}: u32,\n");
        }
        fields += &format!("    {PLACEMENT}: u32,\n");
    }
    // Bound after the storage buffers.
    let mut textures = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        for input in run_time_inputs(rule, source.dimension)? {
            let slot = &input.contract.id;
            if !called_stages(rule, called).any(|stage| stage.reads.contains(slot)) {
                continue;
            }
            bound_inputs.push(match RuleInputKind::of(input) {
                RuleInputKind::Image => {
                    let name = rule_input_name(index, slot);
                    textures.push(name.clone());
                    let accepts = (input.contract.simple())
                        .map(|simple| simple.accepts.clone())
                        .with_internal_context(|| format!("the image `{slot}` is a Bundle"))?;
                    BoundInput {
                        name,
                        rule: rule.id.clone(),
                        slot: slot.clone(),
                        binding: InputBinding::Texture { accepts },
                    }
                }
                RuleInputKind::Value => uniform_input(index, &rule.id, input, &mut fields)?,
            });
        }
    }
    let mut bindings = Bindings::new();
    wgsl += &parameters_wgsl(&fields, &mut bindings);
    let mut attribute_bindings = Vec::new();
    let mut neighbor_bindings = Vec::new();
    let mut column_bindings = Vec::new();
    let bound = (plan.attributes.iter()).filter(|attribute| match purpose {
        // A derived attribute only where the kernel writes it: never loaded, it is read as its
        // parts' product.
        Purpose::Update(_) | Purpose::PoolUpdate(_) => match attribute.key {
            AttributeKey::Derived(_) => attribute.storage == Storage::ReadWrite,
            AttributeKey::Role(_)
            | AttributeKey::Custom(..)
            | AttributeKey::Column(_)
            | AttributeKey::Source
            | AttributeKey::SizePart(_) => attribute.storage != Storage::Folded,
        },
        Purpose::Spawn { .. } => attribute.storage != Storage::Folded,
        Purpose::Seed {
            attribute: seeded, ..
        } => attribute.key == *seeded,
        Purpose::Emit => false,
    });
    for attribute in bound {
        let name = attribute_binding(&attribute.key, rules)?;
        // A seeding kernel writes its attribute's first value, a spawning one every attribute's.
        let access = match (purpose, attribute.storage) {
            (Purpose::Seed { .. } | Purpose::Spawn { .. }, _)
            | (Purpose::Update(_) | Purpose::PoolUpdate(_), Storage::ReadWrite) => {
                Access::ReadWrite
            }
            (Purpose::Update(_) | Purpose::PoolUpdate(_), Storage::Folded | Storage::ReadOnly)
            | (Purpose::Emit, _) => Access::Read,
        };
        bindings.array(access, &name, attribute_wgsl_type(attribute.encoding)?);
        attribute_bindings.push((attribute.key.clone(), name));
    }
    let mut next_neighbor_bindings = Vec::new();
    if let Some((_, grid)) = traversed {
        for (name, element) in GRID_BINDINGS {
            bindings.array(Access::Read, name, element);
        }
        if part.is_some_and(UpdatePart::is_after_the_cut) {
            let position = plan.attribute(&AttributeKey::Role(ElementRole::Position))?;
            bindings.array(
                Access::Read,
                GRID_SORTED_POSITIONS,
                attribute_wgsl_type(position.encoding)?,
            );
        }
        let next_copies = match part {
            Some(UpdatePart::IntermediateConstraints) => {
                iterated_neighbor_reads(grid, &constraint_writes(plan, rules))
            }
            Some(UpdatePart::Whole | UpdatePart::Prediction | UpdatePart::LastConstraints)
            | None => Vec::new(),
        };
        for key in &grid.reads {
            let ty = attribute_wgsl_type(plan.attribute(key)?.encoding)?;
            let name = neighbor_binding(key, rules)?;
            bindings.array(Access::Read, &name, ty);
            neighbor_bindings.push((key.clone(), name));
            if next_copies.contains(key) {
                let name = next_neighbor_binding(key, rules)?;
                bindings.array(Access::ReadWrite, &name, ty);
                next_neighbor_bindings.push((key.clone(), name));
            }
        }
    }
    if let Purpose::Seed { from_columns, .. } | Purpose::Spawn { from_columns } = purpose {
        for key in from_columns {
            let encoding = column_encoding(key, plan, source.dimension)?;
            let name = column_binding(key, rules)?;
            bindings.array(Access::Read, &name, attribute_wgsl_type(encoding)?);
            column_bindings.push((key.clone(), name));
        }
    }
    if let Purpose::Update(_) | Purpose::Seed { .. } = purpose {
        bindings.storage(Access::Read, ROW_COUNT, "u32");
    }
    pool::declare_pool_bindings(purpose, plan, &mut bindings)?;
    for name in textures {
        bindings.texture(&name, "texture_2d<f32>");
    }
    wgsl += bindings.wgsl();
    Ok(KernelInterface {
        prelude: wgsl,
        bound_inputs,
        attribute_bindings,
        neighbor_bindings,
        next_neighbor_bindings,
        column_bindings,
    })
}

/// What the constraint grid `grid`'s traversal reads of a neighbour that the constraints write,
/// `constrained`: what a pass of them before the last copies anew for the next one
/// (`UpdatePart::IntermediateConstraints`).
fn iterated_neighbor_reads(
    grid: &GridPlan,
    constrained: &HashSet<AttributeKey>,
) -> Vec<AttributeKey> {
    (grid.reads.iter())
        .filter(|key| constrained.contains(key))
        .cloned()
        .collect()
}

/// What the constraints of `plan` write, of `rules`.
fn constraint_writes(plan: &ParticleSystemPlan, rules: &[&RuleInstance]) -> HashSet<AttributeKey> {
    (rules.iter())
        .filter(|rule| plan.constraints.contains(&rule.id))
        .flat_map(|rule| stage_written_fields(rule, StageKind::Constrain))
        .map(|(key, _)| key)
        .collect()
}

/// The encoding a seeding or a spawning kernel reads the column of a Table giving `key` in: a
/// role's storage, else the attribute's.
fn column_encoding(
    key: &AttributeKey,
    plan: &ParticleSystemPlan,
    dimension: Dimension,
) -> Result<Encoding> {
    Ok(match key {
        AttributeKey::Role(role) => role_encoding(*role, dimension),
        AttributeKey::Column(_)
        | AttributeKey::Custom(..)
        | AttributeKey::Source
        | AttributeKey::SizePart(_)
        | AttributeKey::Derived(_) => plan.attribute(key)?.encoding,
    })
}

/// What a kernel is for, which decides what it binds.
#[derive(Clone, Copy)]
enum Purpose<'a> {
    /// Updates a fixed population's particles, one per invocation - in the order of the grid it
    /// traverses for a part after the cut (`UpdatePart::is_after_the_cut`).
    Update(UpdatePart),
    /// Updates a pool's living particles, through its alive list - or the grid, as [`Self::Update`]
    /// does - then, for the part ending the update, its kill rules and its built-in death.
    PoolUpdate(UpdatePart),
    /// Gives birth to one spawner's particles: a Table spawner's from its Table's columns giving
    /// these attributes, a spawner rule's from none.
    Spawn { from_columns: &'a [AttributeKey] },
    /// Decides how many particles each of the system's spawners gives birth to.
    Emit,
    /// Gives `attribute` its first value, from the population's columns giving these attributes
    /// and the Init rules.
    Seed {
        from_columns: &'a [AttributeKey],
        attribute: &'a AttributeKey,
    },
}

impl Purpose<'_> {
    fn update_part(self) -> Option<UpdatePart> {
        match self {
            Purpose::Update(part) | Purpose::PoolUpdate(part) => Some(part),
            Purpose::Spawn { .. } | Purpose::Emit | Purpose::Seed { .. } => None,
        }
    }
}

struct KernelInterface {
    prelude: String,
    bound_inputs: Vec<BoundInput>,
    attribute_bindings: Vec<(AttributeKey, String)>,
    neighbor_bindings: Vec<(AttributeKey, String)>,
    next_neighbor_bindings: Vec<(AttributeKey, String)>,
    column_bindings: Vec<(AttributeKey, String)>,
}

/// The entry point's local holding `key` while a particle is updated, and what its bindings are
/// named after: a custom attribute's is named by its rule's index, apart from the stage results
/// (`Entry::call`). A derived attribute has no local: it is read as its parts' product
/// (`Entry::attribute_read_wgsl`).
fn local_name(key: &AttributeKey, rules: &[&RuleInstance]) -> Result<String> {
    Ok(match key {
        AttributeKey::Role(role) => role.slot_id().to_string(),
        AttributeKey::Custom(id, attribute) => {
            let index = (rules.iter().position(|rule| rule.id == *id))
                .with_internal_context(|| format!("no rule {id} in the system"))?;
            format!("custom{index}_{attribute}")
        }
        // Apart from the roles' and the entry point's own locals.
        AttributeKey::Column(id) => format!("column_{id}"),
        AttributeKey::Source => "source".to_owned(),
        AttributeKey::SizePart(part) => part.name().to_string(),
        AttributeKey::Derived(derived) => derived.name().to_string(),
    })
}

/// The binding of the storage buffer of `key`'s slots.
fn attribute_binding(key: &AttributeKey, rules: &[&RuleInstance]) -> Result<String> {
    Ok(format!("attribute_{}", local_name(key, rules)?))
}

/// The binding of the grid's copy of `key`, in its order, which a kernel traversing the grid
/// reads a neighbour's `key` from.
fn neighbor_binding(key: &AttributeKey, rules: &[&RuleInstance]) -> Result<String> {
    Ok(format!("neighbor_{}", local_name(key, rules)?))
}

/// The binding of the fresh copy of `key`, in the grid's order, which a pass of the constraints
/// before the last writes for the next one to read (`UpdatePart::IntermediateConstraints`).
fn next_neighbor_binding(key: &AttributeKey, rules: &[&RuleInstance]) -> Result<String> {
    Ok(format!("next_neighbor_{}", local_name(key, rules)?))
}

/// [`attribute_binding`] of the role `role`, which names no rule.
pub(super) fn role_binding(role: ElementRole) -> String {
    format!("attribute_{}", role.slot_id())
}

/// The binding of the column of a Table giving its particles `key`, which a seeding or a spawning
/// kernel reads.
fn column_binding(key: &AttributeKey, rules: &[&RuleInstance]) -> Result<String> {
    Ok(format!("table_{}", local_name(key, rules)?))
}

struct Entry<'a> {
    dimension: Dimension,
    random_seed: &'a RandomSeed,
    plan: &'a ParticleSystemPlan,
    rules: &'a [&'a RuleInstance<'a>],
    parts: &'a HashMap<UiNodePath, (usize, PartNames)>,
    /// The part of the condition of each rule whose filter has one.
    conditions: &'a HashMap<UiNodePath, PartNames>,
    written: &'a WrittenNames<'a>,
    attribute_bindings: &'a [(AttributeKey, String)],
    neighbor_bindings: &'a [(AttributeKey, String)],
    next_neighbor_bindings: &'a [(AttributeKey, String)],
    column_bindings: &'a [(AttributeKey, String)],
}

impl Entry<'_> {
    /// A fixed population's update `part`, one particle per invocation.
    fn update_wgsl(&self, part: UpdatePart) -> Result<String> {
        let (mut body, slot) = self.slot_variable(part)?;
        body += &self.loads(slot)?;
        let (stages, changed) = self.update_stages(part, slot)?;
        body += &stages;
        body += &self.stores(&changed, slot)?;
        body += &self.next_neighbor_copies()?;
        self.entry_point(&body)
    }

    /// The statements binding the slot of the particle the invocation `index` of the update's
    /// `part` updates, and the name of the variable holding it: the slot the grid sorted at
    /// `index` after the cut, else a fixed population's row `index`, or a pool's slot `index` in
    /// its alive list.
    fn slot_variable(&self, part: UpdatePart) -> Result<(String, &'static str)> {
        if part.is_after_the_cut() {
            let slots = self.written.prelude_item(GRID_SLOTS)?;
            return Ok((format!("    let slot = {slots}[index];\n"), "slot"));
        }
        Ok(match self.plan.mode {
            Mode::Fixed => (String::new(), "index"),
            Mode::Pool => (format!("    let slot = {ALIVE}[index];\n"), "slot"),
        })
    }

    /// What the update's `part` runs on the locals of the particle whose slot the variable
    /// `slot_variable` holds - every rule's forces summed, then the integration; the constraints
    /// in order; then `evolve` - and the attributes it changes.
    fn update_stages(&self, part: UpdatePart, slot_variable: &str) -> Result<(String, Changed)> {
        // The aliases are gone from the written parts: naga resolves them.
        let mut body = String::new();
        let mut changed = HashSet::new();
        if let Some((_, grid)) = part.grid(self.plan) {
            let neighbors = NeighborReads {
                bindings: self.neighbor_bindings,
                at: "sorted",
            };
            // Where the grid sorted the particle, which a pass before may have moved it from.
            let walked_from = if part.is_after_the_cut() {
                format!(
                    "{}[index]",
                    self.written.prelude_item(GRID_SORTED_POSITIONS)?
                )
            } else {
                "position".to_owned()
            };
            let walk = Walk {
                slot_variable,
                walked_from: &walked_from,
            };
            body += &self.traversal(&grid.rules, StageKind::Interact, &neighbors, &walk)?;
        }
        if part.predicts() {
            let (prediction, predicted) = self.prediction()?;
            body += &prediction;
            changed.extend(predicted);
        }
        if part.constrains() {
            let mut constraints = String::new();
            for id in &self.plan.constraints {
                let output = self.call(id, StageKind::Constrain, &mut constraints)?;
                let (assigned, written) = self.assign_outputs(id, StageKind::Constrain, &output)?;
                constraints += &assigned;
                changed.extend(written);
            }
            // Cut, the update runs a kernel per iteration instead (`UpdateKernels::passes`).
            let iterations = self.plan.iterations.get();
            if part == UpdatePart::Whole && iterations > 1 && !constraints.is_empty() {
                constraints = format!(
                    "    for (var iteration = 0u; iteration < {iterations}u; iteration++) {{\n{constraints}    }}\n"
                );
            }
            body += &constraints;
        }
        if part.ends_the_update() {
            body += &self.evolve()?;
            changed.extend(self.plan.evolve_compositions.keys().cloned());
            // A derived attribute stored is the product of its parts as the step leaves them.
            changed.extend(Derived::iter().map(AttributeKey::Derived));
        }
        let changed = match part {
            UpdatePart::Whole => Changed::Every,
            UpdatePart::Prediction
            | UpdatePart::IntermediateConstraints
            | UpdatePart::LastConstraints => Changed::Only(changed),
        };
        Ok((body, changed))
    }

    /// Every rule's forces summed, then the integration and the aging, and the attributes they
    /// change.
    fn prediction(&self) -> Result<(String, Vec<AttributeKey>)> {
        let vec = attribute_wgsl_type(force_encoding(self.dimension))?;
        let mut body = format!("    var force = {vec}();\n");
        let mut force_outputs = Vec::new();
        for id in &self.plan.forces {
            let output = self.call(id, StageKind::Force, &mut body)?;
            body += &output.when_passed(format!(
                "force += {}.{};",
                output.result,
                self.member(id, StageKind::Force, "force")?
            ));
            force_outputs.push((id.clone(), output));
        }
        body += &self.compose_all(
            &self.plan.force_compositions,
            StageKind::Force,
            &force_outputs,
        )?;
        let mut changed: Vec<AttributeKey> = self.plan.force_compositions.keys().cloned().collect();
        if self.plan.integrate {
            if !self.plan.forces.is_empty() {
                body += "    velocity += force * parameters.dt;\n";
                changed.push(AttributeKey::Role(ElementRole::Velocity));
            }
            body += "    position += velocity * parameters.dt;\n";
            changed.push(AttributeKey::Role(ElementRole::Position));
        }
        if self.plan.advance_age {
            body += "    age += parameters.dt;\n";
            changed.push(AttributeKey::Role(ElementRole::Age));
        }
        Ok((body, changed))
    }

    /// Each attribute a pass of the constraints before the last changed of those neighbours read,
    /// stored into its fresh copy at the particle's index in the grid's order, for the next pass
    /// to read (`UpdatePart::IntermediateConstraints`).
    fn next_neighbor_copies(&self) -> Result<String> {
        let mut copies = String::new();
        for (key, name) in self.next_neighbor_bindings {
            copies += &format!(
                "    {}[index] = {};\n",
                self.written.prelude_item(name)?,
                self.attribute_read_wgsl(key)?
            );
        }
        Ok(copies)
    }

    /// Each particle's first value of `seeded`: from its population's columns, the row's index as
    /// its id when the population has none, each other attribute's default, then the Init rules
    /// reaching it.
    fn seed_wgsl(&self, birth: &Birth, seeded: &AttributeKey) -> Result<String> {
        let mut body = String::new();
        for attribute in self
            .plan
            .attributes
            .iter()
            .filter(|attribute| has_local(attribute))
        {
            let local = local_name(&attribute.key, self.rules)?;
            let column = self.column(&attribute.key)?;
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
            self.attribute_read_wgsl(seeded)?
        );
        self.entry_point(&body)
    }

    /// The compute entry point running `body` once per particle of a fixed population, `index`
    /// being the particle's: the invocations past the last particle return at once. Bound by the
    /// population's count, which a Table counted on the GPU (`DtnImagePixels`'s) knows only
    /// there: its buffers' lengths are then their capacity.
    fn entry_point(&self, body: &str) -> Result<String> {
        Ok(format!(
            "@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {{
    let index = id.x;
    if index >= {ROW_COUNT} {{ return; }}
{body}}}
"
        ))
    }

    /// Each attribute's local, loaded from its buffer at the index `at` names, or folded to its
    /// default.
    fn loads(&self, at: &str) -> Result<String> {
        let mut loads = String::new();
        for attribute in self
            .plan
            .attributes
            .iter()
            .filter(|attribute| has_local(attribute))
        {
            let local = local_name(&attribute.key, self.rules)?;
            let value = match attribute.storage {
                Storage::Folded => self.default_wgsl(attribute)?,
                Storage::ReadOnly | Storage::ReadWrite => {
                    format!("{}[{at}]", self.binding(&attribute.key)?)
                }
            };
            loads += &format!("    var {local} = {value};\n");
        }
        Ok(loads)
    }

    /// The value of `key` a stage, a filter or a store reads: its local, or for a derived
    /// attribute, its value computed from its parts' locals as they are now.
    fn attribute_read_wgsl(&self, key: &AttributeKey) -> Result<String> {
        match key {
            AttributeKey::Derived(derived) => {
                let [first, second] = derived.parts();
                Ok(derived.wgsl([
                    local_name(&first, self.rules)?,
                    local_name(&second, self.rules)?,
                ]))
            }
            AttributeKey::Role(_)
            | AttributeKey::Custom(..)
            | AttributeKey::Column(_)
            | AttributeKey::Source
            | AttributeKey::SizePart(_) => local_name(key, self.rules),
        }
    }

    fn default_wgsl(&self, attribute: &super::Attribute) -> Result<String> {
        match &attribute.key {
            AttributeKey::Role(_) | AttributeKey::SizePart(_) | AttributeKey::Derived(_) => {
                attribute.key.default_wgsl(self.dimension)
            }
            // A particle of no Table copying the column holds zero.
            AttributeKey::Custom(..) | AttributeKey::Column(_) => {
                Ok(format!("{}()", attribute_wgsl_type(attribute.encoding)?))
            }
            // Folded in a fixed population only, whose particles are all its population's: a
            // pool keeps it whenever a filter tests it.
            AttributeKey::Source => match self.plan.mode {
                Mode::Fixed => Ok(format!(
                    "{}u",
                    source_hash(population_birth(self.plan)?.source.id())
                )),
                Mode::Pool => Err(internal_error!("a pool's hidden source folded")),
            },
        }
    }

    /// Each read-write attribute of `changed`, stored into its buffer at the index `at` names.
    fn stores(&self, changed: &Changed, at: &str) -> Result<String> {
        let mut stores = String::new();
        for attribute in &self.plan.attributes {
            let is_changed = match changed {
                Changed::Every => true,
                Changed::Only(changed) => changed.contains(&attribute.key),
            };
            if attribute.storage != Storage::ReadWrite || !is_changed {
                continue;
            }
            stores += &format!(
                "    {}[{at}] = {};\n",
                self.binding(&attribute.key)?,
                self.attribute_read_wgsl(&attribute.key)?
            );
        }
        Ok(stores)
    }

    /// Each rule of `rules`' sum of what its stage `stage` returns over the particle's neighbours,
    /// in `neighbors<index>`: one walk of the cells around the particle in the grid (`grid.rs`),
    /// each rule taking the neighbours within its own reach, read as `neighbors` says, as `walk`
    /// says.
    // TODO(Particles) a filtered neighbour rule traverses for every particle, its filter tested
    // only on the stage taking its sum.
    fn traversal(
        &self,
        rules: &[UiNodePath],
        stage: StageKind,
        neighbors: &NeighborReads,
        walk: &Walk,
    ) -> Result<String> {
        let mut declarations = String::new();
        let mut interactions = String::new();
        for id in rules {
            let (declaration, interaction) = self.interaction(id, stage, neighbors)?;
            declarations += &declaration;
            interactions += &interaction;
        }
        let position =
            self.neighbor_attribute_wgsl(&AttributeKey::Role(ElementRole::Position), neighbors)?;
        let per_neighbor = format!(
            "                let offset = {position} - position;
                let distance_squared = dot(offset, offset);
{interactions}"
        );
        Ok(declarations + &self.cell_walk(&per_neighbor, walk)?)
    }

    /// The rule `id`'s part of a traversal: the declarations of its sum, `neighbors<index>`, and
    /// of its reach; then the block adding what its stage `stage` returns for a neighbour within
    /// its reach.
    fn interaction(
        &self,
        id: &UiNodePath,
        stage: StageKind,
        neighbors: &NeighborReads,
    ) -> Result<(String, String)> {
        let rule = self.rule(id)?;
        let (index, part) = self.part(id)?;
        let (neighbor_rule, reflected) = (rule.rule.neighbors.as_ref())
            .zip(rule.rule.stage(stage))
            .with_internal_context(|| format!("{id} reads no neighbours"))?;
        let input = (reflected.input.as_ref())
            .with_internal_context(|| format!("an `{}` with no input", stage.function_name()))?;
        let reach = match &neighbor_rule.reach {
            NeighborReach::Radius(radius) => {
                format!(
                    "max({}(), 0.0)",
                    self.written.part_item(part, radius.as_str())?
                )
            }
            // The cell size, as large as the largest extent alive (`grid.rs`): the rule tells
            // whether the shapes touch.
            NeighborReach::Touching => self.cell_size_wgsl()?,
        };
        let mut declaration = format!(
            "    var neighbors{index} = {}();\n    let reach{index} = {reach};\n",
            self.written.part_item(part, &neighbor_rule.sum.name)?,
        );
        // One stream over every neighbour, in the grid's order, which is the same each run.
        if reflected.draws_random {
            declaration.push_str(&random_seed_wgsl(id, stage, self.random_seed));
        }
        let input_struct = self.written.part_item(part, &input.name)?;
        let others = (input.fields.iter())
            .map(|field| self.neighbor_field_wgsl(rule, field, neighbors))
            .collect::<Result<Vec<_>>>()?;
        let mut sums = String::new();
        for field in &neighbor_rule.sum.fields {
            let member = self
                .written
                .part_member(part, &neighbor_rule.sum.name, field)?;
            sums += &format!(
                "                    neighbors{index}.{member} += interacted{index}.{member};\n"
            );
        }
        let block = format!(
            "                if distance_squared < reach{index} * reach{index} {{
                    let interacted{index} = {function}({input_struct}({mine}), {input_struct}({others}));
{sums}                }}
",
            function = self.written.part_item(part, stage.function_name())?,
            mine = self.input_values(rule, input)?.join(", "),
            others = others.join(", "),
        );
        Ok((declaration, block))
    }

    /// The walk `walk` over every other particle in the cells around the particle's in the grid,
    /// each cell once whatever their hashes, running `per_neighbor` for each, `other` its slot and
    /// `sorted` its index in the grid's order.
    fn cell_walk(&self, per_neighbor: &str, walk: &Walk) -> Result<String> {
        let Walk {
            slot_variable,
            walked_from,
        } = walk;
        let cells = cell_count_around(self.dimension);
        let item = |name| self.written.prelude_item(name);
        Ok(format!(
            "    {{
        let cell = {cell_of}({walked_from}, {cell_size});
        var visited: array<u32, {cells}>;
        for (var around = 0u; around < {cells}u; around++) {{
            let hash = {hash}({around_fn}(cell, around));
            var seen = false;
            for (var earlier = 0u; earlier < around; earlier++) {{
                seen = seen || visited[earlier] == hash;
            }}
            visited[around] = hash;
            if seen {{ continue; }}
            let end = {ranges}[2u * hash + 1u];
            for (var sorted = {ranges}[2u * hash]; sorted < end; sorted++) {{
                let other = {slots}[sorted];
                if other == {slot_variable} {{ continue; }}
{per_neighbor}            }}
        }}
    }}
",
            cell_of = item(GRID_CELL_OF)?,
            cell_size = self.cell_size_wgsl()?,
            hash = item(GRID_HASH)?,
            around_fn = item(GRID_CELL_AROUND)?,
            ranges = item(GRID_RANGES)?,
            slots = item(GRID_SLOTS)?,
        ))
    }

    /// The grid's cell size, which its buffer holds as the bits of an `f32` (`grid.rs`).
    fn cell_size_wgsl(&self) -> Result<String> {
        Ok(format!(
            "bitcast<f32>({}[0])",
            self.written.prelude_item(GRID_CELL_SIZE)?
        ))
    }

    /// The value of `field` of `rule`'s input at a neighbour, read as `neighbors` says.
    fn neighbor_field_wgsl(
        &self,
        rule: &RuleInstance,
        field: &Field,
        neighbors: &NeighborReads,
    ) -> Result<String> {
        match field {
            Field::Derived(derived) => {
                let [first, second] = derived.parts();
                Ok(derived.wgsl([
                    self.neighbor_attribute_wgsl(&first, neighbors)?,
                    self.neighbor_attribute_wgsl(&second, neighbors)?,
                ]))
            }
            Field::Role(_) | Field::SizePart(_) | Field::Custom(_) => {
                let key = (attribute_key(rule, field))
                    .internal_context("every field but `force` is an attribute")?;
                let read = self.neighbor_attribute_wgsl(&key, neighbors)?;
                match self.rule_view(rule, &key)? {
                    Some((stored, view)) => converted_wgsl(&read, &stored, &view),
                    None => Ok(read),
                }
            }
            Field::Force => Err(internal_error!("a neighbour's `force` read")),
        }
    }

    /// `key` at a neighbour: read from the binding `neighbors` gives it, or folded to its
    /// default.
    fn neighbor_attribute_wgsl(
        &self,
        key: &AttributeKey,
        neighbors: &NeighborReads,
    ) -> Result<String> {
        let attribute = self.plan.attribute(key)?;
        match attribute.storage {
            Storage::Folded => self.default_wgsl(attribute),
            Storage::ReadOnly | Storage::ReadWrite => {
                let name = (neighbors.bindings.iter())
                    .find(|(candidate, _)| candidate == key)
                    .map(|(_, name)| name.as_str())
                    .with_internal_context(|| format!("a neighbour's {key:?}, unbound"))?;
                Ok(format!(
                    "{}[{}]",
                    self.written.prelude_item(name)?,
                    neighbors.at
                ))
            }
        }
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
        order: &[UiNodePath],
        compositions: &BTreeMap<AttributeKey, Composition>,
        kind: StageKind,
    ) -> Result<String> {
        let mut body = String::new();
        let mut outputs = Vec::new();
        let last_writer: HashMap<&AttributeKey, UiNodePath> = (compositions.iter())
            .filter_map(|(key, composition)| {
                let writers = writer_ids(composition, kind);
                let last = order.iter().rev().find(|id| writers.contains(id))?;
                Some((key, last.clone()))
            })
            .collect();
        for id in order {
            let output = self.call(id, kind, &mut body)?;
            outputs.push((id.clone(), output));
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
        outputs: &[(UiNodePath, Called)],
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
        outputs: &[(UiNodePath, Called)],
    ) -> Result<String> {
        // Each write counts only for a particle its writer's filter passed.
        let write = |id: &UiNodePath, mode: WriteMode| -> Result<String> {
            let output = (outputs.iter())
                .find(|(writer, _)| writer == id)
                .map(|(_, output)| output)
                .with_internal_context(|| format!("no output of {id} to compose {key:?}"))?;
            let written = format!(
                "{}.{}",
                output.result,
                self.member(id, kind, &field_label(key))?
            );
            Ok(output.when_passed(self.write_statement(self.rule(id)?, key, mode, &written)?))
        };
        let mut body = String::new();
        if let Some(Writer::Rule(id, _)) = &composition.set {
            body += &write(id, WriteMode::Set)?;
        }
        for id in &composition.multiply {
            body += &write(id, WriteMode::Multiply)?;
        }
        for id in &composition.add {
            body += &write(id, WriteMode::Add)?;
        }
        Ok(body)
    }

    /// The statement composing `written`, what `rule` wrote of `key`, onto `key`'s local as `mode`
    /// says, in the encoding `rule` writes it in: a local in another (`Entry::rule_view`) is
    /// converted into it, combined, and converted back, so a rule's Multiply means what its
    /// author wrote.
    fn write_statement(
        &self,
        rule: &RuleInstance,
        key: &AttributeKey,
        mode: WriteMode,
        written: &str,
    ) -> Result<String> {
        let local = local_name(key, self.rules)?;
        let operator = match mode {
            WriteMode::Set => None,
            WriteMode::Multiply => Some("*"),
            WriteMode::Add => Some("+"),
        };
        Ok(match (self.rule_view(rule, key)?, operator) {
            (None, None) => format!("{local} = {written};"),
            (None, Some(operator)) => format!("{local} {operator}= {written};"),
            (Some((stored, view)), None) => {
                format!("{local} = {};", converted_wgsl(written, &view, &stored)?)
            }
            (Some((stored, view)), Some(operator)) => {
                let combined = format!(
                    "{} {operator} {written}",
                    converted_wgsl(&local, &stored, &view)?
                );
                format!("{local} = {};", converted_wgsl(&combined, &view, &stored)?)
            }
        })
    }

    /// The encodings `key` is stored in and `rule` reads and writes it in, when they differ: a role
    /// it declares another encoding of (`ReflectedRule::role_view`). `None` where they are one.
    /// Per rule, never one hidden working encoding: see `305-Every Encoding Declared.md`.
    fn rule_view(
        &self,
        rule: &RuleInstance,
        key: &AttributeKey,
    ) -> Result<Option<(Encoding, Encoding)>> {
        let AttributeKey::Role(role) = key else {
            return Ok(None);
        };
        let stored = role_encoding(*role, self.dimension);
        let view = rule.rule.role_view(*role, self.dimension)?;
        Ok((stored != view).then_some((stored, view)))
    }

    /// A constraint's writes, each composed in sequence onto the previous constraints', and the
    /// attributes they write.
    fn assign_outputs(
        &self,
        id: &UiNodePath,
        kind: StageKind,
        output: &Called,
    ) -> Result<(String, Vec<AttributeKey>)> {
        let rule = self.rule(id)?;
        let mut body = String::new();
        let mut written = Vec::new();
        for (key, field) in stage_written_fields(rule, kind) {
            if self.plan.attribute(&key).is_err() {
                continue;
            }
            let member = format!(
                "{}.{}",
                output.result,
                self.member(id, kind, &field_label(&key))?
            );
            body += &output.when_passed(self.write_statement(
                rule,
                &key,
                rule.rule.write_mode(&field),
                &member,
            )?);
            written.push(key);
        }
        Ok((body, written))
    }

    /// Calls `id`'s stage `kind` with its input struct built from the locals, binds its result,
    /// and for a stage its rule's filter decides, whether the particle passed it.
    fn call(&self, id: &UiNodePath, kind: StageKind, body: &mut String) -> Result<Called> {
        let rule = self.rule(id)?;
        let (index, part) = self.part(id)?;
        let stage = rule
            .rule
            .stage(kind)
            .with_internal_context(|| format!("{id} has no stage {}", kind.function_name()))?;
        let mut arguments = match &stage.input {
            Some(input) => format!(
                "{}({})",
                self.written.part_item(part, &input.name)?,
                self.input_values(rule, input)?.join(", ")
            ),
            None => String::new(),
        };
        // The stage taking its neighbours' sum, which the traversal summed.
        if (rule.rule.neighbors.as_ref()).is_some_and(|neighbors| neighbors.sum_taker == kind) {
            arguments += &format!(", neighbors{index}");
        }
        let output = format!("result{index}_{}", kind.function_name());
        if stage.draws_random {
            body.push_str(&random_seed_wgsl(id, kind, self.random_seed));
        }
        body.push_str(&format!(
            "    let {output} = {}({arguments});\n",
            self.written.part_item(part, kind.function_name())?
        ));
        let passes = match self.filter_test(rule, kind)? {
            Some(test) => {
                let passes = format!("passes{index}_{}", kind.function_name());
                body.push_str(&format!("    let {passes} = {test};\n"));
                Some(passes)
            }
            None => None,
        };
        Ok(Called {
            result: output,
            passes,
        })
    }

    /// Whether a particle passes `rule`'s filter for its stage `kind`, as a WGSL boolean over the
    /// locals: of one of its sources - besides on `init`, which joins only their births - and
    /// its condition holding. `None` when every particle passes.
    fn filter_test(&self, rule: &RuleInstance, kind: StageKind) -> Result<Option<String>> {
        if !kind.is_filtered() {
            return Ok(None);
        }
        let mut tests = Vec::new();
        if kind != StageKind::Init && !rule.filter.sources.is_empty() {
            let source = local_name(&AttributeKey::Source, self.rules)?;
            tests.push(source_test(&source, &rule.filter.sources));
        }
        if let Some(condition) = self.conditions.get(&rule.id) {
            let reads =
                (rule.filter).condition_reads(&self.plan.copied_columns(), self.dimension)?;
            let arguments = (reads.iter())
                .map(|(key, _)| self.attribute_read_wgsl(key))
                .collect::<Result<Vec<_>>>()?;
            tests.push(format!(
                "{}({})",
                self.written.part_item(condition, CONDITION)?,
                arguments.join(", ")
            ));
        }
        Ok((!tests.is_empty()).then(|| tests.join(" && ")))
    }

    fn input_values(&self, rule: &RuleInstance, input: &StageStruct) -> Result<Vec<String>> {
        (input.fields.iter())
            .map(|field| match field {
                Field::Force => Ok("force".to_owned()),
                Field::Role(_) | Field::Derived(_) | Field::SizePart(_) | Field::Custom(_) => {
                    let key = (attribute_key(rule, field))
                        .internal_context("every field but `force` is an attribute")?;
                    let read = self.attribute_read_wgsl(&key)?;
                    match self.rule_view(rule, &key)? {
                        Some((stored, view)) => converted_wgsl(&read, &stored, &view),
                        None => Ok(read),
                    }
                }
            })
            .collect()
    }

    fn member(&self, id: &UiNodePath, kind: StageKind, field: &str) -> Result<String> {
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

    fn rule(&self, id: &UiNodePath) -> Result<&RuleInstance<'_>> {
        (self.rules.iter().find(|rule| rule.id == *id).copied())
            .with_internal_context(|| format!("no rule {id} in the system"))
    }

    fn part(&self, id: &UiNodePath) -> Result<&(usize, PartNames)> {
        (self.parts.get(id)).with_internal_context(|| format!("no part composed for {id}"))
    }

    /// The written name of the buffer of `key`'s slots.
    fn binding(&self, key: &AttributeKey) -> Result<&str> {
        let name = (self.attribute_bindings.iter())
            .find(|(candidate, _)| candidate == key)
            .map(|(_, name)| name.as_str())
            .with_internal_context(|| format!("{key:?} has no buffer"))?;
        self.written.prelude_item(name)
    }

    /// The read of the Table's column giving `key` at the row `index`, if the kernel binds one.
    fn column(&self, key: &AttributeKey) -> Result<Option<String>> {
        let Some((_, name)) = (self.column_bindings.iter()).find(|(candidate, _)| candidate == key)
        else {
            return Ok(None);
        };
        Ok(Some(format!("{}[index]", self.written.prelude_item(name)?)))
    }
}

/// `value`, a WGSL expression of `from`, as one of `to`, of its kind: converted where they differ -
/// a colour's space and alpha, an angle's unit - by the runtime's functions, which every kernel's
/// prelude declares (`encoding_conversion_wgsl`), as an image's texels are.
fn converted_wgsl(value: &str, from: &Encoding, to: &Encoding) -> Result<String> {
    if from == to {
        return Ok(value.to_owned());
    }
    match (from, to) {
        (Encoding::Color { .. }, Encoding::Color { .. }) => {
            TexelConversion::between(from, to, ColorLosses::default())?.wgsl_applied_to(value)
        }
        (
            Encoding::Angle { unit: from, .. } | Encoding::Rotation2D { unit: from, .. },
            Encoding::Angle { unit: to, .. } | Encoding::Rotation2D { unit: to, .. },
        ) => Ok(wgsl_angle_converted(value, *from, *to)),
        _ => Err(internal_error!(
            "a particle attribute of {from:?} converted into {to:?}"
        )),
    }
}

/// Whose neighbours a traversal walks: the particle whose slot the variable `slot_variable`
/// holds, from the cell `walked_from`, a position, falls in.
struct Walk<'a> {
    slot_variable: &'a str,
    walked_from: &'a str,
}

/// What a part of the update changes, which it stores.
enum Changed {
    Every,
    Only(HashSet<AttributeKey>),
}

/// Where a traversal of the grid reads its neighbours' attributes: each from its binding, at the
/// index `at` names. The kernel never writes them, so every neighbour is read as the grid, or the
/// pass of the constraints before, left it.
struct NeighborReads<'a> {
    bindings: &'a [(AttributeKey, String)],
    at: &'a str,
}

/// What a kernel's entry point binds of a stage it called (`Entry::call`).
struct Called {
    /// The binding of what it returned.
    result: String,
    /// The binding of whether the particle passed its rule's filter; `None` when every particle
    /// does.
    passes: Option<String>,
}

impl Called {
    /// The statement `statement`, run only for a particle that passed the filter.
    fn when_passed(&self, statement: String) -> String {
        match &self.passes {
            Some(passes) => format!("    if {passes} {{ {statement} }}\n"),
            None => format!("    {statement}\n"),
        }
    }
}

fn writer_ids(composition: &Composition, kind: StageKind) -> Vec<UiNodePath> {
    let set = match &composition.set {
        Some(Writer::Rule(id, stage)) if *stage == kind => Some(id),
        Some(Writer::Rule(..) | Writer::Column(_)) | None => None,
    };
    (set.into_iter())
        .chain(&composition.multiply)
        .chain(&composition.add)
        .cloned()
        .collect()
}

/// The name a rule's struct gives the field for `key`.
fn field_label(key: &AttributeKey) -> String {
    match key {
        AttributeKey::Role(role) => role.slot_id().to_string(),
        AttributeKey::Custom(_, attribute) => attribute.to_string(),
        AttributeKey::Column(id) => id.to_string(),
        AttributeKey::Source => "source".to_owned(),
        AttributeKey::SizePart(part) => part.name().to_string(),
        AttributeKey::Derived(derived) => derived.name().to_string(),
    }
}

/// Whether a kernel holds `attribute` in a local while it runs: every attribute but a derived
/// one, read as its parts' product.
fn has_local(attribute: &super::Attribute) -> bool {
    !matches!(attribute.key, AttributeKey::Derived(_))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::particles::ParticleShape;
    use crate::particles::shape::SHAPE_CONSTANT;
    use crate::particles::system::binding_of;
    use crate::particles::{
        DeclaredAttribute, ParticleFilter, ParticleRuleSource, PerDimension, Population,
        ReflectedRule, TableSpawner, neighbors_within_radius, plan_particle_system, reflect_rule,
    };
    use crate::particles::{Derived, touching_neighbors, ui_node_path};
    use slots::{ColorSpace, DeclaredInput, declared_input_slots};
    use std::collections::HashSet;
    use std::num::NonZeroU32;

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
    /// Halves the opacity and keeps the position in a box.
    const BOX: &str = r"
struct ConstrainIn { opacity: f32, position: Vec }
struct ConstrainOut { opacity: f32, position: Vec }
fn constrain(p: ConstrainIn) -> ConstrainOut {
    return ConstrainOut(0.5 * p.opacity, clamp(p.position, Vec(-size()), Vec(size())));
}
";

    /// Each attribute is seeded by a kernel of its own, binding its buffer and the population's
    /// columns; only the Init rules reach it, and only they have parameters in it.
    #[test]
    fn a_seeding_kernel_stores_one_attribute_from_the_columns_and_the_init_rules() {
        let gravity = rule(GRAVITY, "strength");
        let init_velocity = rule(INIT_VELOCITY, "speed");
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules: vec![instance(1, &gravity), instance(2, &init_velocity)],
            populations: vec![Population {
                id: ui_node_path(0, 9),
                seeded: vec![AttributeKey::Role(ElementRole::Position)],
            }],
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let velocity = AttributeKey::Role(ElementRole::Velocity);
        let kernel = seed_kernel(&source, &plan, &velocity).unwrap();
        verify_valid(&kernel);
        assert_eq!(
            (kernel.attribute_bindings.iter())
                .map(|(key, _)| key)
                .collect::<Vec<_>>(),
            vec![&velocity]
        );
        assert_eq!(kernel.column_bindings.len(), 1);
        assert!(
            (kernel.bound_inputs.iter()).all(|parameter| parameter.rule == ui_node_path(0, 2)),
            "{:?}",
            kernel.bound_inputs
        );
        assert!(
            update_kernel(&source, &plan, UpdatePart::Whole)
                .unwrap()
                .bound_inputs
                .iter()
                .all(|parameter| parameter.rule == ui_node_path(0, 1))
        );
    }

    #[test]
    fn the_update_kernel_composes_forces_integration_and_evolve() {
        let gravity = rule(GRAVITY, "strength");
        let drag = rule(DRAG, "amount");
        let fade = rule(FADE, "unused");
        let kernel = update_kernel_of(vec![
            instance(1, &gravity),
            instance(2, &drag),
            instance(3, &fade),
        ]);
        // Fade never reads its input.
        assert_eq!(kernel.bound_inputs.len(), 2);
        assert!(
            (kernel.attribute_bindings.iter())
                .any(|(key, _)| *key == AttributeKey::Role(ElementRole::Position))
        );
    }

    /// An attribute is composed once its last writer ran - the Set, then the Multiply, then the
    /// Add - before the rules reading it are called.
    #[test]
    fn evolve_writes_that_multiply_and_add_compose_after_their_writers() {
        let fade = rule(FADE, "unused");
        let flicker = rule_with(
            r"
struct EvolveIn { opacity: f32 }
struct EvolveOut { opacity: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(amount()); }
",
            "amount",
            |source| source.multiply = vec![SlotId::new("opacity").unwrap()],
        );
        let glow = rule_with(
            r"
struct EvolveOut { opacity: f32 }
fn evolve() -> EvolveOut { return EvolveOut(amount()); }
",
            "amount",
            |source| source.add = vec![SlotId::new("opacity").unwrap()],
        );
        let size_by_opacity = rule(
            r"
struct EvolveIn { opacity: f32 }
struct EvolveOut { scale: Vec }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(Vec(p.opacity * amount())); }
",
            "amount",
        );
        let kernel = update_kernel_of(vec![
            instance(1, &glow),
            instance(2, &flicker),
            instance(3, &fade),
            instance(4, &size_by_opacity),
        ]);
        let lines: Vec<&str> = kernel.wgsl.lines().collect();
        let writes = writes_of(&kernel, "opacity");
        let [set, multiply, add] = writes[..] else {
            panic!("{writes:?} in\n{}", kernel.wgsl);
        };
        assert!(set < multiply && multiply < add, "{}", kernel.wgsl);
        assert!(lines[multiply].contains(" * ") && lines[add].contains(" + "));
        // The reader is the fourth part composed.
        let reader_call = (lines.iter())
            .position(|line| line.contains("= p3_evolve("))
            .unwrap();
        assert!(add < reader_call, "{}", kernel.wgsl);
    }

    /// The particle Table's `size` is `base_size * scale` as the step left them: the kernel stores
    /// their product, and a rule reading `size` - declared before the rule writing `scale` - is
    /// called after `scale` is written.
    #[test]
    fn the_stored_size_is_the_product_of_its_parts_after_the_step() {
        let reader = rule(
            r"
struct EvolveIn { size: Vec }
struct EvolveOut { opacity: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.size.x * amount()); }
",
            "amount",
        );
        let shrink = rule(
            r"
struct EvolveIn { normalized_age: f32 }
struct EvolveOut { scale: Vec }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(Vec(amount() * p.normalized_age)); }
",
            "amount",
        );
        let kernel = update_kernel_of(vec![instance(1, &reader), instance(2, &shrink)]);
        let module = naga::front::wgsl::parse_str(&kernel.wgsl).unwrap();
        let entry = &module.entry_points[0].function;
        let size_binding = binding_of(&kernel, &AttributeKey::Derived(Derived::Size)).unwrap();
        let statements: Vec<&naga::Statement> = entry.body.iter().collect();
        // Where the local `scale` is last assigned, and where the rule reading `size` is called.
        let scale_written = (statements.iter())
            .rposition(|statement| match statement {
                naga::Statement::Store { pointer, .. } => {
                    local_named(entry, *pointer) == Some("scale")
                }
                _ => false,
            })
            .unwrap_or_else(|| panic!("`scale` is never written in\n{}", kernel.wgsl));
        let reader_called = (statements.iter())
            .position(|statement| match statement {
                naga::Statement::Call { function, .. } => {
                    takes_member(&module, &module.functions[*function], "size")
                }
                _ => false,
            })
            .unwrap_or_else(|| panic!("the reader is never called in\n{}", kernel.wgsl));
        assert!(scale_written < reader_called, "{}", kernel.wgsl);
        let stored = (statements.iter()).find_map(|statement| match statement {
            naga::Statement::Store { pointer, value }
                if stored_global(&module, entry, *pointer) == Some(size_binding) =>
            {
                Some(&entry.expressions[*value])
            }
            _ => None,
        });
        assert!(
            matches!(
                stored,
                Some(naga::Expression::Binary {
                    op: naga::BinaryOperator::Multiply,
                    ..
                })
            ),
            "{}",
            kernel.wgsl
        );
    }

    /// `size` equal to `base_size` while `scale` folds is bound by no kernel; and only a kernel
    /// composing a rule naming `PARTICLE_SHAPE_IS_BOX` declares it, so that the others stay as
    /// they are whatever the shape.
    #[test]
    fn a_kernel_binds_and_declares_only_what_its_rules_need() {
        let grow = rule(
            r"
struct EvolveOut { base_size: Vec }
fn evolve() -> EvolveOut { return EvolveOut(Vec(amount())); }
",
            "amount",
        );
        let kernel = update_kernel_of(vec![instance(1, &grow)]);
        assert!(binding_of(&kernel, &AttributeKey::Derived(Derived::Size)).is_err());
        assert!(!kernel.wgsl.contains(SHAPE_CONSTANT), "{}", kernel.wgsl);
        let boxed = rule(
            r"
struct EvolveOut { opacity: f32 }
fn evolve() -> EvolveOut { return EvolveOut(select(amount(), 1.0, PARTICLE_SHAPE_IS_BOX)); }
",
            "amount",
        );
        let kernel = update_kernel_of(vec![instance(1, &boxed)]);
        assert!(kernel.wgsl.contains(SHAPE_CONSTANT), "{}", kernel.wgsl);
    }

    /// The name of the local variable `pointer` points to, if it does.
    fn local_named(
        function: &naga::Function,
        pointer: naga::Handle<naga::Expression>,
    ) -> Option<&str> {
        match function.expressions[pointer] {
            naga::Expression::LocalVariable(local) => {
                function.local_variables[local].name.as_deref()
            }
            _ => None,
        }
    }

    /// The name of the global array an element of which `pointer` points to, if it does.
    fn stored_global<'a>(
        module: &'a naga::Module,
        function: &naga::Function,
        pointer: naga::Handle<naga::Expression>,
    ) -> Option<&'a str> {
        let (naga::Expression::Access { base, .. } | naga::Expression::AccessIndex { base, .. }) =
            function.expressions[pointer]
        else {
            return None;
        };
        match function.expressions[base] {
            naga::Expression::GlobalVariable(global) => {
                module.global_variables[global].name.as_deref()
            }
            _ => None,
        }
    }

    /// Whether `function`'s first argument is a struct with a member named `member`.
    fn takes_member(module: &naga::Module, function: &naga::Function, member: &str) -> bool {
        (function.arguments.first()).is_some_and(|argument| {
            match &module.types[argument.ty].inner {
                naga::TypeInner::Struct { members, .. } => {
                    (members.iter()).any(|candidate| candidate.name.as_deref() == Some(member))
                }
                _ => false,
            }
        })
    }

    /// The second constraint reads what the first wrote, each write assigned as it returns.
    #[test]
    fn two_constraints_compose_in_sequence() {
        let soft = rule(BOX, "size");
        let hard = rule_with(BOX, "size", |source| source.hard = true);
        let kernel = update_kernel_of(vec![instance(1, &hard), instance(2, &soft)]);
        assert_eq!(writes_of(&kernel, "position").len(), 2, "{}", kernel.wgsl);
    }

    /// A constraint's role whose `drive_<role>` toggle is off keeps the value it had.
    #[test]
    fn an_undriven_role_of_a_constraint_is_not_assigned() {
        let bounds = rule(BOX, "size");
        let mut constraint = instance(1, &bounds);
        constraint.undriven = HashSet::from([ElementRole::Opacity]);
        let kernel = update_kernel_of(vec![constraint]);
        assert!(writes_of(&kernel, "opacity").is_empty(), "{}", kernel.wgsl);
        assert_eq!(writes_of(&kernel, "position").len(), 1, "{}", kernel.wgsl);
    }

    /// A custom attribute named like a stage's result still has a local of its own.
    #[test]
    fn a_custom_attribute_named_like_a_stage_result_does_not_clash_with_it() {
        let phase = rule_with(
            r"
struct EvolveIn { evolve_out: f32 }
struct EvolveOut { evolve_out: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.evolve_out + amount()); }
",
            "amount",
            |source| {
                source.attributes = vec![DeclaredAttribute::custom(
                    SlotId::new("evolve_out").unwrap(),
                    false,
                )];
            },
        );
        update_kernel_of(vec![instance(1, &phase)]);
    }

    const SPRAY: &str = r"
struct SpawnIn { element_id: u32 }
struct SpawnOut { velocity: Vec }
fn emit_count() -> u32 { return 3u; }
fn ended() -> bool { return speed() < 0.0; }
fn spawn(p: SpawnIn) -> SpawnOut { var up = Vec(); up.y = speed() * f32(p.element_id % 3u); return SpawnOut(up); }
";
    const AGE: &str = r"
struct EvolveIn { age: f32 }
struct EvolveOut { age: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.age + dt()); }
";
    const KILL_OLD: &str = r"
struct KillIn { age: f32 }
fn kill(p: KillIn) -> bool { return p.age > lifetime(); }
";

    /// A pool's kernels validate: the emit kernel serving two spawners, each one's spawning
    /// kernel running its `spawn` then the Init rules reaching it, the update over the alive list
    /// ending with the kill rule, the gather of the output Table and the push of a grown pool's
    /// slots.
    #[test]
    fn a_pools_kernels_validate() {
        let spray = rule(SPRAY, "speed");
        let init_velocity = rule(INIT_VELOCITY, "speed");
        let gravity = rule(GRAVITY, "strength");
        let age = rule(AGE, "unused");
        let kill = rule(KILL_OLD, "lifetime");
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules: vec![
                instance(1, &spray),
                instance(2, &spray),
                instance(3, &gravity),
                instance(4, &age),
                instance(5, &kill),
            ],
            populations: Vec::new(),
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        verify_valid(&emit_kernel(&source, &plan).unwrap());
        for index in 0..2 {
            let kernel = spawn_kernel(&source, &plan, index).unwrap();
            verify_valid(&kernel);
            // The spawner's and the Init rules' inputs alone.
            assert_eq!(kernel.bound_inputs.len(), 1);
        }
        let update = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
        verify_valid(&update);
        assert!(update.wgsl.contains("_kill("), "{}", update.wgsl);
        let rules = sorted(&source.rules);
        let gathered: Vec<(AttributeKey, slots::Encoding)> = (plan.attributes.iter())
            .map(|attribute| (attribute.key.clone(), attribute.encoding))
            .collect();
        verify_valid_wgsl(&gather_kernel(&gathered, &rules).unwrap().wgsl);
        verify_valid_wgsl(PUSH_SLOTS_WGSL);
        // An Init rule reaching every spawner is in each spawning kernel, the spawner's own
        // velocity turned off.
        let mut sprayed = instance(1, &spray);
        sprayed.undriven = HashSet::from([ElementRole::Velocity]);
        let source = SystemSource {
            rules: vec![sprayed, instance(2, &init_velocity)],
            ..source
        };
        let plan = plan_particle_system(&source).unwrap();
        let kernel = spawn_kernel(&source, &plan, 0).unwrap();
        verify_valid(&kernel);
        assert!(kernel.wgsl.contains("_init("), "{}", kernel.wgsl);
    }

    /// A pool's kernels validate with a Table spawner beside a spawner rule: the emit kernel
    /// reading its Table's rows, its spawning kernel its columns - its role-less one copied into
    /// its particles, the spawner rule's holding zero - the update appending the deaths, and the
    /// gather the copied column with the roles.
    #[test]
    fn a_pools_kernels_validate_with_a_table_spawner() {
        // Ending in a digit, which no binding does.
        let weight = SlotId::new("weight2").unwrap();
        let number = slots::Encoding::Number(slots::FloatWidth::F32);
        let spray = rule(SPRAY, "speed");
        let init_velocity = rule(INIT_VELOCITY, "speed");
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules: vec![
                RuleInstance {
                    undriven: HashSet::from([ElementRole::Velocity]),
                    ..instance(1, &spray)
                },
                instance(2, &init_velocity),
            ],
            populations: Vec::new(),
            table_spawners: vec![TableSpawner {
                id: ui_node_path(0, 5),
                given: vec![
                    AttributeKey::Role(ElementRole::Position),
                    AttributeKey::Role(ElementRole::Color),
                ],
                copied_columns: vec![(weight.clone(), number)],
            }],
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let emit = emit_kernel(&source, &plan).unwrap();
        verify_valid(&emit);
        assert!(emit.wgsl.contains(&rows_binding(1)), "{}", emit.wgsl);
        let table = spawn_kernel(&source, &plan, 1).unwrap();
        verify_valid(&table);
        assert_eq!(table.column_bindings.len(), 3);
        assert!(!table.wgsl.contains("_spawn("), "{}", table.wgsl);
        let mut pass = table.unwired_pass("spawn").unwrap();
        for (_, binding) in table
            .attribute_bindings
            .iter()
            .chain(&table.column_bindings)
        {
            assert!(
                pass.input_pin(binding).is_ok(),
                "{binding}:\n{}",
                table.wgsl
            );
        }
        let column = AttributeKey::Column(weight);
        let rule_spawn = spawn_kernel(&source, &plan, 0).unwrap();
        verify_valid(&rule_spawn);
        assert!(
            rule_spawn
                .attribute_bindings
                .iter()
                .any(|(key, _)| *key == column),
            "{}",
            rule_spawn.wgsl
        );
        let update = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
        verify_valid(&update);
        assert!(update.wgsl.contains(DEATHS_COUNT), "{}", update.wgsl);
        let gathered: Vec<(AttributeKey, slots::Encoding)> = (plan.table_columns().into_iter())
            .map(|(_, attribute)| (attribute.key.clone(), attribute.encoding))
            .chain([(column, number)])
            .collect();
        let gather = gather_kernel(&gathered, &sorted(&source.rules)).unwrap();
        verify_valid_wgsl(&gather.wgsl);
        verify_valid_wgsl(&deaths_copy_wgsl(&stored_roles(&plan)).unwrap());
    }

    const JITTER: &str = r"
struct ForceOut { force: Vec }
fn force() -> ForceOut { return ForceOut(amount() * random_direction()); }
";
    const INIT_RANDOM_VELOCITY: &str = r"
struct InitOut { velocity: Vec }
fn init() -> InitOut { return InitOut(speed() * random_in_ball()); }
";
    const RANDOM_SPRAY: &str = r"
struct SpawnOut { velocity: Vec }
fn emit_count() -> u32 { return u32(speed() * random()); }
fn spawn() -> SpawnOut { return SpawnOut(random_direction()); }
";

    /// A kernel calling a rule drawing random numbers in a step takes the step index, which
    /// seeds them anew each step - the emit kernel too, which runs for no particle; one whose
    /// rules draw none takes none, nor does a seeding kernel, which runs outside any step.
    #[test]
    fn a_kernel_takes_the_step_index_when_it_draws_random_numbers_in_a_step() {
        let takes_step = |kernel: &Kernel| {
            verify_valid(kernel);
            (DtnAllInOneComputePass::new(&kernel.wgsl, crate::gpu_helpers::TextureReads::NONE)
                .unwrap()
                .input_pins()
                .iter())
            .any(|pin| pin.name() == STEP)
        };
        let jitter = rule(JITTER, "amount");
        let gravity = rule(GRAVITY, "strength");
        assert!(takes_step(&update_kernel_of(vec![instance(1, &jitter)])));
        assert!(!takes_step(&update_kernel_of(vec![instance(1, &gravity)])));

        let init_velocity = rule(INIT_RANDOM_VELOCITY, "speed");
        let velocity = AttributeKey::Role(ElementRole::Velocity);
        for dimension in [Dimension::Two, Dimension::Three] {
            let source = SystemSource {
                dimension,
                shape: ParticleShape::Disk,
                rules: vec![instance(1, &init_velocity), instance(2, &jitter)],
                populations: vec![Population {
                    id: ui_node_path(0, 9),
                    seeded: vec![AttributeKey::Role(ElementRole::Position)],
                }],
                table_spawners: Vec::new(),
                external_reads: Vec::new(),
            };
            let plan = plan_particle_system(&source).unwrap();
            let seed = seed_kernel(&source, &plan, &velocity).unwrap();
            verify_valid(&seed);
            verify_valid(&update_kernel(&source, &plan, UpdatePart::Whole).unwrap());
            // A pass binds no 3D vector yet.
            if dimension == Dimension::Two {
                assert!(!takes_step(&seed));
            }
        }

        let spray = rule(RANDOM_SPRAY, "speed");
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules: vec![instance(1, &spray)],
            populations: Vec::new(),
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        assert!(takes_step(&emit_kernel(&source, &plan).unwrap()));
        assert!(takes_step(&spawn_kernel(&source, &plan, 0).unwrap()));
    }

    /// A kernel takes what the stages it calls need, not what the rest of their rules do: the
    /// update of a rule drawing only in `init` takes no step index nor placement, and only the
    /// inputs its own stages read; a spawning kernel, the spawner's `spawn` inputs and not those
    /// only its `emit_count` reads.
    #[test]
    fn a_kernel_takes_only_what_the_stages_it_calls_need() {
        let names = |kernel: &Kernel| -> Vec<String> {
            verify_valid(kernel);
            (DtnAllInOneComputePass::new(&kernel.wgsl, crate::gpu_helpers::TextureReads::NONE)
                .unwrap()
                .input_pins()
                .iter())
            .map(|pin| pin.name().to_owned())
            .collect()
        };
        let declared: Vec<DeclaredInput> = serde_json::from_str(
            r#"[{"id": "speed", "type": {"kind": "Number"}, "default": 1.0},
                {"id": "fade", "type": {"kind": "Number"}, "default": 0.5}]"#,
        )
        .unwrap();
        let born_moving = reflect_rule(&ParticleRuleSource {
            wgsl: r"
struct InitOut { velocity: Vec }
fn init() -> InitOut { return InitOut(speed() * random_direction()); }
struct EvolveOut { opacity: f32 }
fn evolve() -> EvolveOut { return EvolveOut(fade()); }
"
            .to_owned(),
            inputs: PerDimension::same(declared_input_slots(&declared).unwrap()),
            attributes: Vec::new(),
            multiply: Vec::new(),
            add: Vec::new(),
            hard: false,
            min_rate: None,
            needs: Vec::new(),
            iterations: None,
        })
        .unwrap();
        let update = update_kernel_of(vec![instance(1, &born_moving)]);
        let taken = names(&update);
        assert!(!taken.iter().any(|name| name == STEP || name == PLACEMENT));
        assert_eq!(update.bound_inputs.len(), 1, "{:?}", update.bound_inputs);
        assert_eq!(update.bound_inputs[0].slot.as_str(), "fade");

        let spray = rule(RANDOM_SPRAY, "speed");
        let reads_speed_in_emit_only = rule(
            r"
fn emit_count() -> u32 { return u32(speed()); }
fn spawn() -> SpawnOut { return SpawnOut(Vec()); }
struct SpawnOut { velocity: Vec }
",
            "speed",
        );
        for spawner in [&spray, &reads_speed_in_emit_only] {
            let source = SystemSource {
                dimension: Dimension::Two,
                shape: ParticleShape::Disk,
                rules: vec![instance(1, spawner)],
                populations: Vec::new(),
                table_spawners: Vec::new(),
                external_reads: Vec::new(),
            };
            let plan = plan_particle_system(&source).unwrap();
            let spawn = spawn_kernel(&source, &plan, 0).unwrap();
            verify_valid(&spawn);
            assert!(spawn.bound_inputs.is_empty(), "{:?}", spawn.bound_inputs);
            let emit = emit_kernel(&source, &plan).unwrap();
            verify_valid(&emit);
            assert_eq!(emit.bound_inputs.len(), 1);
        }
    }

    /// A stage reading `normalized_age` is given its age over its lifetime, the age advanced by
    /// the built-in aging; a pool's update kills a particle whose age reached its lifetime, with
    /// its kill rules, through one death.
    #[test]
    fn the_built_in_aging_and_death_compose() {
        let over_life = rule(
            r"
struct EvolveIn { normalized_age: f32 }
struct EvolveOut { opacity: f32 }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(amount() * p.normalized_age); }
",
            "amount",
        );
        let fixed = update_kernel_of(vec![instance(1, &over_life)]);
        assert!(
            (fixed.attribute_bindings.iter())
                .any(|(key, _)| *key == AttributeKey::Role(ElementRole::Age)),
            "{}",
            fixed.wgsl
        );

        let spray = rule(SPRAY, "speed");
        let kill = rule(KILL_OLD, "lifetime");
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules: vec![
                instance(1, &spray),
                instance(2, &over_life),
                instance(3, &kill),
            ],
            populations: Vec::new(),
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let update = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
        verify_valid(&update);
        assert_eq!(
            update.wgsl.matches("(&dead_count)").count(),
            1,
            "{}",
            update.wgsl
        );
    }

    /// A neighbour rule drawing random numbers as it meets its neighbours.
    const JOSTLE: &str = r"
struct InteractIn { position: Vec, opacity: f32 }
struct Jostle { push: Vec, count: f32 }
fn interact(p: InteractIn, other: InteractIn) -> Jostle {
    return Jostle((p.position - other.position) * other.opacity + random_direction(), 1.0);
}
struct ForceIn { velocity: Vec }
struct ForceOut { force: Vec }
fn force(p: ForceIn, neighbors: Jostle) -> ForceOut { return ForceOut(neighbors.push - p.velocity); }
";

    /// The update traversing the grid validates in both dimensions - the 27 cells around a
    /// particle in 3D, which no system runs yet - reading its radius, and the grid's copy of the
    /// neighbours' `position`, their `opacity` folded.
    #[test]
    fn the_update_traverses_the_grid_in_both_dimensions() {
        let jostle = rule_with(JOSTLE, "radius", |source| {
            source.needs = neighbors_within_radius();
        });
        for dimension in [Dimension::Two, Dimension::Three] {
            let source = SystemSource {
                dimension,
                shape: ParticleShape::Disk,
                rules: vec![instance(1, &jostle)],
                populations: vec![Population {
                    id: ui_node_path(0, 9),
                    seeded: vec![AttributeKey::Role(ElementRole::Position)],
                }],
                table_spawners: Vec::new(),
                external_reads: Vec::new(),
            };
            let plan = plan_particle_system(&source).unwrap();
            let kernel = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
            verify_valid(&kernel);
            assert_eq!(kernel.bound_inputs.len(), 1, "{:?}", kernel.bound_inputs);
            let neighbor_reads: Vec<&AttributeKey> = (kernel.neighbor_bindings.iter())
                .map(|(key, _)| key)
                .collect();
            assert_eq!(neighbor_reads, [&AttributeKey::Role(ElementRole::Position)]);
        }
    }

    /// Collision: each particle pushed out of the neighbours it touches.
    const COLLIDE: &str = r"
struct InteractIn { position: Vec, size: Vec }
struct Push { away: Vec, count: f32 }
fn interact(p: InteractIn, other: InteractIn) -> Push {
    let offset = p.position - other.position;
    let overlap = 0.5 * (largest_side(p.size) + largest_side(other.size)) - length(offset);
    return Push(select(Vec(), 0.5 * overlap * normalize(offset), overlap > 0.0), 1.0);
}
struct ConstrainIn { position: Vec }
struct ConstrainOut { position: Vec }
fn constrain(p: ConstrainIn, neighbors: Push) -> ConstrainOut {
    return ConstrainOut(p.position + neighbors.away / max(neighbors.count, 1.0));
}
";

    /// A system whose constraint reads its neighbours is cut after the integration, in both modes
    /// and both dimensions: the prediction integrates and traverses no grid; each pass of the
    /// constraints before the last copies the positions it moves for the next; the last evolves, and
    /// a pool's kills.
    #[test]
    fn a_neighbor_constraint_cuts_the_update_into_valid_kernels() {
        let collide = rule_with(COLLIDE, "unused", |source| {
            source.needs = vec![touching_neighbors()];
            source.iterations = NonZeroU32::new(3);
        });
        let gravity = rule(GRAVITY, "strength");
        let spray = rule(SPRAY, "speed");
        let position = AttributeKey::Role(ElementRole::Position);
        for dimension in [Dimension::Two, Dimension::Three] {
            let system = |rules, populations| SystemSource {
                dimension,
                shape: ParticleShape::Box,
                rules,
                populations,
                table_spawners: Vec::new(),
                external_reads: Vec::new(),
            };
            let fixed = system(
                vec![instance(1, &gravity), instance(2, &collide)],
                vec![Population {
                    id: ui_node_path(0, 9),
                    seeded: vec![position.clone()],
                }],
            );
            let pool = system(
                vec![
                    instance(1, &gravity),
                    instance(2, &collide),
                    instance(3, &spray),
                ],
                Vec::new(),
            );
            for source in [fixed, pool] {
                let plan = plan_particle_system(&source).unwrap();
                let kernels = update_kernels(&source, &plan).unwrap();
                let passes = kernels.passes();
                let parts: Vec<UpdatePart> = passes.iter().map(|(part, _)| *part).collect();
                assert_eq!(
                    parts,
                    [
                        UpdatePart::Prediction,
                        UpdatePart::IntermediateConstraints,
                        UpdatePart::IntermediateConstraints,
                        UpdatePart::LastConstraints
                    ]
                );
                for (part, kernel) in &passes {
                    verify_valid(kernel);
                    let traverses = !kernel.neighbor_bindings.is_empty();
                    assert_eq!(traverses, *part != UpdatePart::Prediction, "{part:?}");
                    let copies: Vec<&AttributeKey> = (kernel.next_neighbor_bindings.iter())
                        .map(|(key, _)| key)
                        .collect();
                    match part {
                        UpdatePart::IntermediateConstraints => assert_eq!(copies, [&position]),
                        _ => assert!(copies.is_empty(), "{part:?}"),
                    }
                }
            }
        }
    }

    /// A rule reads and writes `color` in the encoding it declares: one in sRGB has what it sets
    /// decoded into the linear storage, and what it multiplies by combined in sRGB - the stored
    /// colour encoded first; one in the storage's encoding converts nothing.
    #[test]
    fn a_rule_reads_and_writes_a_colour_in_the_space_it_declares() {
        let tint = |space: ColorSpace, mode: Option<&str>| {
            rule_with(
                r"
struct EvolveIn { color: vec4<f32> }
struct EvolveOut { color: vec4<f32> }
fn evolve(p: EvolveIn) -> EvolveOut { return EvolveOut(p.color * amount()); }
",
                "amount",
                |source| {
                    source.attributes = vec![DeclaredAttribute {
                        space: Some(slots::DeclaredSpace::Color(space)),
                        alpha: Some(slots::AlphaEncoding::Straight),
                        ..DeclaredAttribute::custom(ElementRole::Color.slot_id(), false)
                    }];
                    if mode.is_some() {
                        source.multiply = vec![ElementRole::Color.slot_id()];
                    }
                },
            )
        };
        let calls = |rule: &ReflectedRule| -> (bool, bool) {
            let kernel = update_kernel_of(vec![instance(1, rule)]);
            let (module, _) =
                crate::parse_wgsl::parse_validated_wgsl(&kernel.wgsl, "the kernel").unwrap();
            let has = |name: &str| {
                (module.functions.iter())
                    .any(|(_, function)| function.name.as_deref() == Some(name))
            };
            (has("texel_decoded_from_srgb"), has("texel_encoded_to_srgb"))
        };
        assert_eq!(calls(&tint(ColorSpace::Srgb, None)), (true, true));
        assert_eq!(
            calls(&tint(ColorSpace::Srgb, Some("multiply"))),
            (true, true)
        );
        assert_eq!(calls(&tint(ColorSpace::LinearSrgb, None)), (false, false));
        let set_in_srgb = rule_with(
            r"
struct EvolveOut { color: vec4<f32> }
fn evolve() -> EvolveOut { return EvolveOut(vec4<f32>(amount())); }
",
            "amount",
            |source| {
                source.attributes = vec![DeclaredAttribute {
                    space: Some(slots::DeclaredSpace::Color(ColorSpace::Srgb)),
                    alpha: Some(slots::AlphaEncoding::Straight),
                    ..DeclaredAttribute::custom(ElementRole::Color.slot_id(), false)
                }];
            },
        );
        // Set, never read: decoded into the storage alone.
        assert_eq!(calls(&set_in_srgb), (true, false));
    }

    /// A Multiply in sRGB multiplies the sRGB colour: the stored one encoded, multiplied, decoded
    /// back - never the linear one by what the rule wrote.
    #[test]
    fn a_multiply_in_srgb_combines_in_srgb() {
        let stored = role_encoding(ElementRole::Color, Dimension::Two);
        let srgb = Encoding::Color {
            storage: slots::ColorStorage::float(
                slots::FloatWidth::F32,
                slots::ColorRange::Overshoot,
            ),
            space: ColorSpace::Srgb,
            alpha: slots::AlphaEncoding::Straight,
        };
        let combined = format!(
            "{} * written",
            converted_wgsl("color", &stored, &srgb).unwrap()
        );
        assert!(
            combined.starts_with("texel_encoded_to_srgb(color)"),
            "{combined}"
        );
        assert!(
            converted_wgsl(&combined, &srgb, &stored)
                .unwrap()
                .starts_with("texel_decoded_from_srgb(")
        );
        assert_eq!(converted_wgsl("color", &stored, &stored).unwrap(), "color");
    }

    /// The update kernel of a system of `rules` over a population seeding nothing, validated.
    fn update_kernel_of(rules: Vec<RuleInstance>) -> Kernel {
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules,
            populations: vec![Population {
                id: ui_node_path(0, 99),
                seeded: Vec::new(),
            }],
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let kernel = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
        verify_valid(&kernel);
        kernel
    }

    /// The lines of `kernel` writing a stage's result to `attribute`'s local, as naga writes the
    /// kernel back: `opacity = _e24.opacity;`, `opacity = (_e26 * _e21.opacity);`.
    fn writes_of(kernel: &Kernel, attribute: &str) -> Vec<usize> {
        (kernel.wgsl.lines().enumerate())
            .filter(|(_, line)| {
                line.trim_start().starts_with(&format!("{attribute} = "))
                    && line.contains(&format!(".{attribute}"))
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// Panics, showing the WGSL, unless naga parses and validates it.
    fn verify_valid(kernel: &Kernel) {
        verify_valid_wgsl(&kernel.wgsl);
    }

    fn verify_valid_wgsl(wgsl: &str) {
        crate::parse_wgsl::parse_validated_wgsl(wgsl, "the kernel")
            .unwrap_or_else(|error| panic!("{error}\n{wgsl}"));
    }

    fn rule(wgsl: &str, input: &str) -> ReflectedRule {
        rule_with(wgsl, input, |_| {})
    }

    /// A filtered stage's writes count only for the particles passing its filter, tested where
    /// the stage runs: a force filtered by source and condition, a kill by condition, and an Init
    /// filtered by condition validate, each write behind its test.
    #[test]
    fn a_filtered_stage_s_writes_count_only_for_the_particles_passing_it() {
        let spray = rule(SPRAY, "speed");
        let gravity = rule(GRAVITY, "strength");
        let init_velocity = rule(INIT_VELOCITY, "speed");
        let kill = rule(KILL_OLD, "lifetime");
        let filtered = |counter, rule, sources: Vec<UiNodePath>, condition: &str| RuleInstance {
            filter: ParticleFilter {
                sources,
                condition: Some(condition.to_owned()),
            },
            ..instance(counter, rule)
        };
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules: vec![
                RuleInstance {
                    undriven: HashSet::from([ElementRole::Velocity]),
                    ..instance(1, &spray)
                },
                RuleInstance {
                    undriven: HashSet::from([ElementRole::Velocity]),
                    ..instance(2, &spray)
                },
                filtered(3, &gravity, vec![ui_node_path(0, 2)], "position.y > 0.0"),
                filtered(4, &init_velocity, Vec::new(), "age < 1.0"),
                filtered(5, &kill, Vec::new(), "velocity.y < 0.0"),
            ],
            populations: Vec::new(),
            table_spawners: Vec::new(),
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let binds_its_source = |kernel: &Kernel| {
            (kernel.attribute_bindings.iter()).any(|(key, _)| *key == AttributeKey::Source)
        };
        let update = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
        verify_valid(&update);
        // The source the force tests.
        assert!(binds_its_source(&update), "{}", update.wgsl);
        for index in 0..2 {
            let spawn = spawn_kernel(&source, &plan, index).unwrap();
            verify_valid(&spawn);
            // Its source stored, for the force to test.
            assert!(binds_its_source(&spawn), "{}", spawn.wgsl);
        }
    }

    /// A particle's hidden source is its source's own, whatever the system's other sources: a
    /// spawner added before it, shifting its place among the births, leaves what it writes, so
    /// the living particles keep theirs across the recompile.
    #[test]
    fn a_particle_s_source_is_written_whatever_the_other_sources() {
        let spray = rule(SPRAY, "speed");
        let gravity = rule(GRAVITY, "strength");
        let written_source = |spawners: &[u64]| {
            let mut rules: Vec<RuleInstance> = (spawners.iter())
                .map(|counter| RuleInstance {
                    undriven: HashSet::from([ElementRole::Velocity]),
                    ..instance(*counter, &spray)
                })
                .collect();
            rules.push(RuleInstance {
                filter: ParticleFilter {
                    sources: vec![ui_node_path(0, 3)],
                    condition: None,
                },
                ..instance(10, &gravity)
            });
            let source = SystemSource {
                dimension: Dimension::Two,
                shape: ParticleShape::Disk,
                rules,
                populations: Vec::new(),
                table_spawners: Vec::new(),
                external_reads: Vec::new(),
            };
            let plan = plan_particle_system(&source).unwrap();
            let index = (spawner_births(&plan).iter())
                .position(|birth| *birth.source.id() == ui_node_path(0, 3))
                .unwrap();
            spawn_kernel(&source, &plan, index).unwrap().wgsl
        };
        let hash = format!("{}u", source_hash(&ui_node_path(0, 3)));
        let alone = written_source(&[3]);
        let after_another = written_source(&[1, 3]);
        assert!(alone.contains(&hash), "{alone}");
        assert!(after_another.contains(&hash), "{after_another}");
    }

    /// A user's id ending in a digit - a custom attribute's, a column's, a rule input's - is
    /// renamed by naga's writer in a binding or a uniform member: each is bound by the name the
    /// kernel's WGSL gives it.
    #[test]
    fn bindings_of_ids_ending_in_a_digit_are_bound_by_their_written_names() {
        let declared: Vec<DeclaredInput> = serde_json::from_str(
            r#"[
                {"id": "scale2", "type": {"kind": "Number"}, "default": 1.0},
                {"id": "texture2", "type": {"kind": "Color", "shape": "Image", "with_alpha": true}, "space": "LinearSrgb", "alpha": "Straight"}
            ]"#,
        )
        .unwrap();
        let phased = reflect_rule(&ParticleRuleSource {
            wgsl: r"
struct EvolveIn { position: Vec, phase2: f32 }
struct EvolveOut { phase2: f32, color: vec4<f32> }
fn evolve(p: EvolveIn) -> EvolveOut {
    return EvolveOut(p.phase2 + scale2(), sample_texture2(p.position));
}
"
            .to_owned(),
            inputs: PerDimension::same(declared_input_slots(&declared).unwrap()),
            attributes: vec![
                DeclaredAttribute::custom(SlotId::new("phase2").unwrap(), false),
                crate::particles::declared_roles_of("color: ").remove(0),
            ],
            multiply: Vec::new(),
            add: Vec::new(),
            hard: false,
            min_rate: None,
            needs: Vec::new(),
            iterations: None,
        })
        .unwrap();
        let source = SystemSource {
            dimension: Dimension::Two,
            shape: ParticleShape::Disk,
            rules: vec![instance(1, &phased)],
            populations: Vec::new(),
            table_spawners: vec![TableSpawner {
                id: ui_node_path(0, 5),
                given: vec![AttributeKey::Role(ElementRole::Position)],
                copied_columns: vec![(
                    SlotId::new("weight2").unwrap(),
                    slots::Encoding::Number(slots::FloatWidth::F32),
                )],
            }],
            external_reads: Vec::new(),
        };
        let plan = plan_particle_system(&source).unwrap();
        let update = update_kernel(&source, &plan, UpdatePart::Whole).unwrap();
        assert_eq!(update.bound_inputs.len(), 2, "{}", update.wgsl);
        for kernel in [update, spawn_kernel(&source, &plan, 0).unwrap()] {
            verify_valid(&kernel);
            let mut pass = kernel.unwired_pass("kernel").unwrap();
            let names = (kernel.attribute_bindings.iter())
                .chain(&kernel.column_bindings)
                .map(|(_, name)| name)
                .chain(kernel.bound_inputs.iter().map(|input| &input.name));
            for name in names {
                assert!(pass.input_pin(name).is_ok(), "{name}:\n{}", kernel.wgsl);
            }
        }
    }

    /// The rule `wgsl` reading the Number input `input`, its source edited by `edit` first.
    fn rule_with(
        wgsl: &str,
        input: &str,
        edit: impl FnOnce(&mut ParticleRuleSource),
    ) -> ReflectedRule {
        let declared: Vec<DeclaredInput> = serde_json::from_str(&format!(
            r#"[{{"id": "{input}", "type": {{"kind": "Number"}}, "default": 1.0}}]"#
        ))
        .unwrap();
        let mut source = ParticleRuleSource {
            wgsl: wgsl.to_owned(),
            inputs: PerDimension::same(declared_input_slots(&declared).unwrap()),
            attributes: crate::particles::declared_roles_of(wgsl),
            multiply: Vec::new(),
            add: Vec::new(),
            hard: false,
            min_rate: None,
            needs: Vec::new(),
            iterations: None,
        };
        edit(&mut source);
        reflect_rule(&source).unwrap()
    }

    fn instance(counter: u64, rule: &ReflectedRule) -> RuleInstance<'_> {
        RuleInstance {
            id: ui_node_path(0, counter),
            rule,
            undriven: HashSet::new(),
            filter: ParticleFilter::default(),
        }
    }
}
