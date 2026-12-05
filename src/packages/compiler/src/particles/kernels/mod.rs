//! The WGSL of a particle system's kernels, composed with [`WgslComposer`] from its rules and its
//! [`ParticleSystemPlan`]: a prelude declaring the parameters uniform and one storage buffer per
//! stored attribute, one part per rule instance - composed in the system's dimension, which names
//! the ValueType families - and an entry point running one particle per invocation.

use super::bindings::{Access, Bindings, declare_and_connect_array, declare_elements};
use super::filter::{CONDITION, source_test};
use super::generated::{
    RandomSeed, RuleInputKind, SlotBinding, parameter_stored_as, random_seed_wgsl,
    rule_prelude_wgsl, slot_bound_functions_wgsl, uniform_parameter_wgsl_type,
};
use super::grid::{
    GRID_BINDINGS, GRID_CELL_AROUND, GRID_CELL_OF, GRID_CELL_SIZE, GRID_HASH, GRID_RANGES,
    GRID_SLOTS, GRID_SORTED_POSITIONS, cell_count_around, grid_functions_wgsl,
};
use super::rule_functions::{FunctionRead, RuleFunction, rule_leaf_names};
use super::step::RuleArgumentOwner;
use super::system_plan::{attribute_key, sorted, source_hash, stage_written_members};
use super::{
    AttributeKey, Birth, Composition, Derived, Dimension, Field, GridKind, GridPlan, Mode,
    NeighborReach, ParticleSystemPlan, RuleInstance, SimulationRole, SpawnSource, Stage,
    StageMember, StageOutput, StageParameter, Storage, SystemSource, Writer, attribute_wgsl_type,
    force_encoding, role_code_encoding, role_encoding,
};
use super::{ParticleShape, is_filtered};
use crate::gpu_helpers::{
    HirAllInOneComputePass, LeafBinding, LeafBindingKind, TextureReads, UniformFields,
    linear_sampler,
};
use crate::hir_graph::HirGraph;
use crate::ir::parameter_wgsl_type;
use crate::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use crate::uniform_field::wgsl_type_of;
use crate::wgsl_composer::{CodeEnvironment, PartFunction, PartNames, WgslComposer, WrittenNames};
use runtime::UiNodePath;
use runtime::gpu::encoding_conversion::EncodingConversion;
use runtime::operations::prelude::DtyCount;
use slots::Compose;
use slots::{Accepts, DeclaredEncoding, ElementRole, Encoding, InputSlot, SlotId, Whose};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU32;
use strum::IntoEnumIterator;
use utils::{OptionExt, Result, ResultExt, internal_error, unsupported_error};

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

/// How many invocations a workgroup of a kernel running one particle - or one element - per
/// invocation has, written once for every constant below.
macro_rules! spread_workgroup_size {
    () => {
        "64"
    };
}

/// The workgroup size of a kernel running one particle - or one element - per invocation.
pub(super) const SPREAD_WORKGROUP_SIZE: &str = spread_workgroup_size!();
/// The parameters of the entry point of a kernel running one particle - or one element - per
/// invocation, its index [`SPREAD_INDEX_WGSL`]: taking `num_workgroups`, its pass spreads its
/// invocations over rows of workgroups past the GPU's limit per dimension
/// (`HirAllInOneComputePass::new`, `WorkgroupsPastLimit::SpreadOverY`), so it runs any count of
/// them. It bounds the index by its count, which the last row runs past.
pub(super) const SPREAD_INVOCATION_WGSL: &str =
    "@builtin(global_invocation_id) id: vec3u, @builtin(num_workgroups) workgroups: vec3u";
/// The index of an invocation of a kernel taking [`SPREAD_INVOCATION_WGSL`].
pub(super) const SPREAD_INDEX_WGSL: &str = concat!(
    "id.x + id.y * workgroups.x * ",
    spread_workgroup_size!(),
    "u"
);
/// The start of the entry point of a kernel running one particle - or one element - per
/// invocation, up to its `index`: what follows bounds it by its count, then runs its body, and
/// closes the function.
pub(super) const SPREAD_ENTRY_WGSL: &str = concat!(
    "@compute @workgroup_size(",
    spread_workgroup_size!(),
    ")\nfn main(@builtin(global_invocation_id) id: vec3u, @builtin(num_workgroups) workgroups: vec3u) {\n    let index = id.x + id.y * workgroups.x * ",
    spread_workgroup_size!(),
    "u;\n"
);

/// A kernel's WGSL and what its bindings stand for, each by the name its WGSL gives it - a pin of
/// the pass dispatching it - which naga's writer may have changed (a user's id ending in a digit).
pub struct Kernel {
    pub wgsl: String,
    /// What it binds of the rules' inputs the stages it calls read: a value's field of the
    /// `parameters` uniform, after the step's own (`dt`, [`STEP`], [`PLACEMENT`]); for a function
    /// wired into one, each of its leaves - a field, or a texture.
    pub bound_inputs: Vec<BoundInput>,
    /// The sampler of each texture a function filters by the hardware (`ImageFilter::Hardware`),
    /// which no argument feeds: [`Kernel::connect_inputs`] binds a linear one.
    pub hardware_samplers: Vec<String>,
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

/// What a kernel binds of a rule's run-time input: a field of the `parameters` uniform for a value;
/// for a function wired into it, one of its leaves - a field for a single value, a texture for an
/// image.
#[derive(Clone, PartialEq, Debug)]
pub struct BoundInput {
    /// The name of the uniform field, or of the texture binding.
    pub name: String,
    /// The input, or its function's leaf, the call's argument feeding it is of.
    pub owner: RuleArgumentOwner,
    pub binding: InputBinding,
}

/// How a kernel binds an input or a leaf of the function wired into it.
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
        pass: &mut HirAllInOneComputePass,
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
    /// Connects what `pass`, dispatching it, binds of the rules' inputs: each to what `argument`
    /// gives for it, each sampler to a linear one added to `graph`.
    pub fn connect_inputs(
        &self,
        graph: &mut HirGraph,
        pass: &mut HirAllInOneComputePass,
        argument: impl Fn(&BoundInput) -> Result<OutputPin<TypedAtConstruction>>,
    ) -> Result<()> {
        for input in &self.bound_inputs {
            input.connect(pass, argument(input)?)?;
        }
        for sampler in &self.hardware_samplers {
            pass.input_pin(sampler)?
                .connect(graph.add_node(linear_sampler()))?;
        }
        Ok(())
    }

    /// A pass dispatching it, labelled `label`, reading each image the functions wired into its
    /// rules read as they accept it. Its pins are left to connect.
    pub fn unwired_pass(&self, label: &str) -> Result<HirAllInOneComputePass> {
        let reads = (self.bound_inputs.iter())
            .filter_map(|input| match &input.binding {
                InputBinding::Texture { accepts } => Some((input.name.clone(), accepts.clone())),
                InputBinding::Uniform { .. } => None,
            })
            .collect();
        let mut pass = HirAllInOneComputePass::new(&self.wgsl, TextureReads::ByName(reads))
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
    /// a number stands for (`declare_and_connect_array`).
    pub fn connect_array(
        &self,
        pass: &mut HirAllInOneComputePass,
        name: &str,
        buffer: OutputPin<TypedAtConstruction>,
    ) -> Result<()> {
        match (self.elements.iter()).find(|(candidate, _)| candidate == name) {
            Some((_, element)) => declare_and_connect_array(pass, name, *element, buffer),
            None => pass.input_pin(name)?.connect(buffer),
        }
    }

    /// [`Self::unwired_pass`] of a kernel stepping or seeding a fixed population's particles, one
    /// per invocation, its dispatch and its [`ROW_COUNT`] binding wired to `row_count`.
    pub fn population_pass(
        &self,
        label: &str,
        row_count: OutputPin<DtyCount>,
    ) -> Result<HirAllInOneComputePass> {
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
    let called = stages(&birth.init_order, SimulationRole::Init).collect();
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
pub(super) type CalledStages = HashSet<(UiNodePath, SimulationRole)>;

/// The stage `kind` of each rule of `ids`.
pub(super) fn stages(
    ids: &[UiNodePath],
    kind: SimulationRole,
) -> impl Iterator<Item = (UiNodePath, SimulationRole)> + '_ {
    ids.iter().map(move |id| (id.clone(), kind))
}

/// The stages the update's `part` calls, of the neighbour rules' `interact`, the forces, the
/// constraints and `evolve`.
pub(super) fn update_stages(
    plan: &ParticleSystemPlan,
    part: UpdatePart,
) -> impl Iterator<Item = (UiNodePath, SimulationRole)> + '_ {
    fn only_if(runs: bool, rules: &[UiNodePath]) -> &[UiNodePath] {
        if runs { rules } else { &[] }
    }
    let neighbor_rules = part.grid(plan).map_or(&[][..], |(_, grid)| &grid.rules);
    let forces = only_if(part.predicts(), &plan.forces);
    let constraints = only_if(part.constrains(), &plan.constraints);
    let evolve_order = only_if(part.ends_the_update(), &plan.evolve_order);
    stages(neighbor_rules, SimulationRole::Interact)
        .chain(stages(forces, SimulationRole::Force))
        .chain(stages(constraints, SimulationRole::Constraint))
        .chain(stages(evolve_order, SimulationRole::Evolve))
}

/// The stages of `rule` in `called`, among those it defines.
fn called_stages<'a>(
    rule: &'a RuleInstance,
    called: &'a CalledStages,
) -> impl Iterator<Item = &'a Stage> + 'a {
    (called.iter())
        .filter(move |(id, _)| *id == rule.id)
        .filter_map(move |(_, kind)| rule.reflected.stage(*kind))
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
    *fields += &format!("    {name}: {},\n", uniform_parameter_wgsl_type(input)?);
    Ok(BoundInput {
        name,
        owner: RuleArgumentOwner {
            rule: rule.clone(),
            slot: input.contract.id.clone(),
            leaf: None,
        },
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
    let mut lifts = HashMap::new();
    for (index, rule) in rules.iter().enumerate() {
        if !is_called(rule, called) {
            continue;
        }
        let inputs = run_time_inputs(rule);
        let mut composed = Vec::new();
        let mut lifted_parts = Vec::new();
        for function in (source.functions.iter()).filter(|function| {
            function.rule == rule.id && reads_input(rule, called, &function.slot)
        }) {
            let root =
                (function.shader).add_to(&mut composer, &rule_leaf_names(index, &function.slot))?;
            let bound = match function.read_as {
                FunctionRead::Called => root,
                FunctionRead::Lifted => {
                    let (part, lifted) =
                        add_lifted_at_particle_position(&mut composer, function, root)?;
                    lifted_parts.push((function.slot.clone(), part));
                    lifted
                }
            };
            composed.push((function.slot.as_str(), bound));
        }
        if !lifted_parts.is_empty() {
            lifts.insert(rule.id.clone(), lifted_parts);
        }
        let slot_functions = slot_bound_functions_wgsl(&inputs, |input| {
            let slot = &input.contract.id;
            if composed.iter().any(|(bound, _)| *bound == slot.as_str()) {
                return SlotBinding::Composed;
            }
            let owner = RuleArgumentOwner {
                rule: rule.id.clone(),
                slot: slot.clone(),
                leaf: None,
            };
            let is_bound = (interface.bound_inputs.iter()).any(|bound| bound.owner == owner);
            if is_bound {
                SlotBinding::Uniform(rule_input_name(index, slot))
            } else {
                SlotBinding::Unread
            }
        })?;
        let part = composer.add_part(
            &format!("{}\n{slot_functions}", rule.declaration.wgsl()),
            &composed,
            &CodeEnvironment::new(rule.declaration.modules().clone(), Some(source.dimension)),
        )?;
        parts.insert(rule.id.clone(), (index, part));
        let filters_a_called_stage =
            (called_stages(rule, called)).any(|stage| is_filtered(stage.kind));
        if filters_a_called_stage
            && let Some(condition) =
                (rule.filter).condition_wgsl(&plan.copied_columns(), source.dimension)?
        {
            conditions.insert(
                rule.id.clone(),
                composer.add_part(
                    &condition,
                    &[],
                    &CodeEnvironment::of_dimension(source.dimension),
                )?,
            );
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
            frame_delta_wgsl: interface.frame_delta_wgsl,
            shape: source.shape,
            random_seed: &random_seed,
            plan,
            rules: &rules,
            parts: &parts,
            conditions: &conditions,
            lifts: &lifts,
            // Read only where a function is lifted: a system may keep no position.
            particle_position: if lifts.is_empty() {
                None
            } else {
                match purpose {
                    Purpose::Update(_)
                    | Purpose::PoolUpdate(_)
                    | Purpose::Spawn { .. }
                    | Purpose::Seed { .. } => Some(position_in_code(plan, source.dimension)?),
                    Purpose::Emit => None,
                }
            },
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
    let hardware_samplers = (interface.hardware_samplers.iter())
        .map(|name| Ok(composed.binding(name)?.to_owned()))
        .collect::<Result<_>>()?;
    Ok(Kernel {
        wgsl: composed.wgsl,
        bound_inputs,
        hardware_samplers,
        attribute_bindings,
        neighbor_bindings,
        next_neighbor_bindings,
        column_bindings,
        elements,
    })
}

/// The struct of the `parameters` uniform.
const PARAMETERS_STRUCT: &str = "Parameters";

/// The function of the part [`add_lifted_at_particle_position`] adds evaluating its function at
/// a position.
const SET_LIFTED_POSITION: &str = "set_lifted_position";

/// The part reading `function`, lifted into a value input, `root` its function: evaluated once at
/// a position the entry point sets before each call of a stage of its rule reading it
/// ([`SET_LIFTED_POSITION`]), the particle's as it is then, however many times the stage reads
/// the input. Returns it with the function its rule reads the input through.
// TODO(Particles) the same mechanism as a ValueFunction's lifted input (`add_placed_function`,
// `315-Lifting and the Domain Rule.md`), whose entry sets its point from its own arguments: a
// stage would need to be placed as a function of the particle's position, which it reads from
// its locals instead.
fn add_lifted_at_particle_position(
    composer: &mut WgslComposer,
    function: &RuleFunction,
    root: PartFunction,
) -> Result<(PartNames, PartFunction)> {
    let [position] = function.read.parameter_value_types()[..] else {
        return Err(internal_error!(
            "a function lifted into `{}` of no single position",
            function.slot
        ));
    };
    let wgsl = format!(
        "var<private> lifted_value: {value};
fn {SET_LIFTED_POSITION}(at: {position}) {{ lifted_value = wired(at); }}
fn lifted() -> {value} {{ return lifted_value; }}
",
        position = parameter_wgsl_type(position)?,
        value = wgsl_type_of(&function.read.encoding)?,
    );
    let part = composer.add_part(&wgsl, &[("wired", root)], &CodeEnvironment::none())?;
    let lifted = part.function("lifted")?;
    Ok((part, lifted))
}

/// The particle's position, as the rules' code reads it: what a lifted function is called at.
fn position_in_code(plan: &ParticleSystemPlan, dimension: Dimension) -> Result<String> {
    let role = ElementRole::Position;
    let stored = plan.attribute(&AttributeKey::Role(role))?.encoding;
    converted_wgsl(
        role.slot_id().as_str(),
        &stored,
        &role_encoding(role, dimension),
    )
}

/// Whether a stage of `rule` in `called` reads its input `slot`.
fn reads_input(rule: &RuleInstance, called: &CalledStages, slot: &SlotId) -> bool {
    called_stages(rule, called).any(|stage| stage.reads.contains(slot))
}

/// The inputs a rule reads at run time: its compile-time toggles shape the code instead.
pub(super) fn run_time_inputs<'a>(rule: &'a RuleInstance) -> Vec<&'a InputSlot> {
    (rule.reflected.inputs().iter())
        .filter(|input| !input.contract.compile_time)
        .collect()
}

/// The prelude, declaring every binding of the kernel, and what each stands for.
fn kernel_interface(
    source: &SystemSource,
    plan: &ParticleSystemPlan,
    rules: &[&RuleInstance],
    called: &CalledStages,
    purpose: Purpose,
) -> Result<KernelInterface> {
    let mut wgsl = String::new();
    let mut bound_inputs = Vec::new();
    // A seeding kernel runs once, outside any step: no time passes.
    let (mut fields, frame_delta_wgsl) = match purpose {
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
    // Its conversions also convert an attribute between its storage and a rule's view of it
    // (`converted_wgsl`).
    wgsl += rule_prelude_wgsl();
    let part = purpose.update_part();
    let traversed = part.and_then(|part| part.grid(plan));
    if traversed.is_some() {
        wgsl += &grid_functions_wgsl(source.dimension)?;
    }
    let draws_random =
        (rules.iter()).any(|rule| called_stages(rule, called).any(|stage| stage.takes_rng()));
    if draws_random {
        // A seeding kernel runs outside any step: its streams are seeded with none.
        if !matches!(purpose, Purpose::Seed { .. }) {
            fields += &format!("    {STEP}: u32,\n");
        }
        fields += &format!("    {PLACEMENT}: u32,\n");
    }
    // Bound after the storage buffers.
    let mut textures = Vec::new();
    let mut hardware_samplers = Vec::new();
    for (index, rule) in rules.iter().enumerate() {
        for input in run_time_inputs(rule) {
            let slot = &input.contract.id;
            if !reads_input(rule, called, slot) {
                continue;
            }
            let function = (source.functions.iter())
                .find(|function| function.rule == rule.id && function.slot == *slot);
            match (function, RuleInputKind::of(input)) {
                (Some(function), _) => {
                    let names = rule_leaf_names(index, slot);
                    for LeafBinding { name, leaf, kind } in function.shader.bindings(&names) {
                        let binding = match kind {
                            LeafBindingKind::Field(encoding) => {
                                fields += &format!("    {name}: {},\n", wgsl_type_of(encoding)?);
                                InputBinding::Uniform {
                                    stored_as: Some(*encoding),
                                }
                            }
                            LeafBindingKind::Texture(accepts) => {
                                textures.push(name.clone());
                                InputBinding::Texture {
                                    accepts: accepts.clone(),
                                }
                            }
                            // No argument feeds it: `Kernel::connect_inputs` binds a linear one.
                            LeafBindingKind::Sampler => {
                                hardware_samplers.push(name);
                                continue;
                            }
                        };
                        bound_inputs.push(BoundInput {
                            name,
                            owner: RuleArgumentOwner {
                                rule: rule.id.clone(),
                                slot: slot.clone(),
                                leaf: Some(leaf.name.clone()),
                            },
                            binding,
                        });
                    }
                }
                (None, RuleInputKind::Value) => {
                    bound_inputs.push(uniform_input(index, &rule.id, input, &mut fields)?);
                }
                (None, RuleInputKind::Function) => {
                    return Err(internal_error!(
                        "the function input `{slot}` of {} read with no function wired",
                        rule.id
                    ));
                }
            }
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
    for name in &textures {
        bindings.texture(name);
    }
    for name in &hardware_samplers {
        bindings.sampler(name);
    }
    wgsl += bindings.wgsl();
    Ok(KernelInterface {
        prelude: wgsl,
        frame_delta_wgsl,
        bound_inputs,
        hardware_samplers,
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
        .flat_map(|rule| stage_written_members(rule.declared(), SimulationRole::Constraint))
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
    /// The duration of the step, as a stage's parameter playing `frame_delta` is passed it.
    frame_delta_wgsl: &'static str,
    bound_inputs: Vec<BoundInput>,
    /// The sampler of each texture a function filters by the hardware.
    hardware_samplers: Vec<String>,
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
    /// What a stage's parameter playing `frame_delta` is passed.
    frame_delta_wgsl: &'static str,
    /// What a stage's parameter playing `particle_shape` is passed, as its index.
    shape: ParticleShape,
    random_seed: &'a RandomSeed,
    plan: &'a ParticleSystemPlan,
    rules: &'a [&'a RuleInstance<'a>],
    parts: &'a HashMap<UiNodePath, (usize, PartNames)>,
    /// The part of the condition of each rule whose filter has one.
    conditions: &'a HashMap<UiNodePath, PartNames>,
    /// The part of each function lifted into an input of a rule, by the rule
    /// (`add_lifted_at_position`).
    /// The part of each function lifted into an input of a rule, by its slot.
    lifts: &'a HashMap<UiNodePath, Vec<(SlotId, PartNames)>>,
    /// The particle's position, as the rules' code reads it, which a lifted function is called
    /// at; `None` in a kernel running no particle.
    particle_position: Option<String>,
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
            body += &self.traversal(&grid.rules, SimulationRole::Interact, &neighbors, &walk)?;
        }
        if part.predicts() {
            let (prediction, predicted) = self.prediction()?;
            body += &prediction;
            changed.extend(predicted);
        }
        if part.constrains() {
            let mut constraints = String::new();
            for id in &self.plan.constraints {
                let output = self.call(id, SimulationRole::Constraint, &mut constraints)?;
                let (assigned, written) =
                    self.assign_outputs(id, SimulationRole::Constraint, &output)?;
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
            let output = self.call(id, SimulationRole::Force, &mut body)?;
            let member = (self.rule(id)?.declaration)
                .written_members(SimulationRole::Force)
                .iter()
                .find(|member| member.field == Field::Force)
                .with_internal_context(|| format!("{id}'s force returns no force"))?;
            let force = self.written_value(id, SimulationRole::Force, member, &output)?;
            body += &output.when_passed(format!("force += {force};"));
            force_outputs.push((id.clone(), output));
        }
        body += &self.compose_all(
            &self.plan.force_compositions,
            SimulationRole::Force,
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
        body +=
            &self.ordered_stage(&birth.init_order, &birth.compositions, SimulationRole::Init)?;
        body += &format!(
            "    {}[index] = {};\n",
            self.binding(seeded)?,
            self.attribute_read_wgsl(seeded)?
        );
        self.entry_point(&body)
    }

    /// The compute entry point running `body` once per particle of a fixed population, `index`
    /// being the particle's: the invocations past the last particle return at once. Bound by the
    /// population's count, which a Table counted on the GPU (`HirImagePixels`'s) knows only
    /// there: its buffers' lengths are then their capacity.
    fn entry_point(&self, body: &str) -> Result<String> {
        Ok(format!(
            "{SPREAD_ENTRY_WGSL}    if index >= {ROW_COUNT} {{ return; }}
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
        stage: SimulationRole,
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
        stage: SimulationRole,
        neighbors: &NeighborReads,
    ) -> Result<(String, String)> {
        let rule = self.rule(id)?;
        let (index, part) = self.part(id)?;
        let (neighbor_rule, reflected) = (rule.reflected.neighbors.as_ref())
            .zip(rule.reflected.stage(stage))
            .with_internal_context(|| format!("{id} reads no neighbours"))?;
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
        let (rng, seed) = self.random_state(id, reflected, *index);
        declaration.push_str(&seed);
        declaration.push_str(&self.set_lifted_positions_wgsl(id, reflected)?);
        let arguments = self.stage_arguments(rule, reflected, *index, &rng, Some(neighbors))?;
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
                    let interacted{index} = {function}({arguments});
{sums}                }}
",
            function = self.written.part_item(part, &reflected.function_name)?,
            arguments = arguments.join(", "),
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

    /// The value of `field` at a neighbour, read as `neighbors` says, in the encoding `declared`
    /// says `rule` reads it in.
    fn neighbor_field_wgsl(
        &self,
        rule: &RuleInstance,
        field: &Field,
        declared: &DeclaredEncoding,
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
                let key = (attribute_key(&rule.id, field))
                    .internal_context("every field but `force` is an attribute")?;
                let read = self.neighbor_attribute_wgsl(&key, neighbors)?;
                self.as_code_reads(&key, declared, &read)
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
            SimulationRole::Evolve,
        )
    }

    /// The rules of stage `kind` in `order`, each attribute composed once its last writer ran.
    fn ordered_stage(
        &self,
        order: &[UiNodePath],
        compositions: &BTreeMap<AttributeKey, Composition>,
        kind: SimulationRole,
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
        kind: SimulationRole,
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
        kind: SimulationRole,
        outputs: &[(UiNodePath, Called)],
    ) -> Result<String> {
        // Each write counts only for a particle its writer's filter passed.
        let write = |id: &UiNodePath, mode: Compose| -> Result<String> {
            let output = (outputs.iter())
                .find(|(writer, _)| writer == id)
                .map(|(_, output)| output)
                .with_internal_context(|| format!("no output of {id} to compose {key:?}"))?;
            let (_, member) = (stage_written_members(self.rule(id)?.declared(), kind).into_iter())
                .find(|(written, _)| written == key)
                .with_internal_context(|| format!("{id}'s {kind} writes no {key:?}"))?;
            let value = self.written_value(id, kind, &member, output)?;
            Ok(output.when_passed(self.write_statement(key, &member.encoding, mode, &value)?))
        };
        let mut body = String::new();
        if let Some(Writer::Rule(id, _)) = &composition.set {
            body += &write(id, Compose::Set)?;
        }
        for id in &composition.multiply {
            body += &write(id, Compose::Multiply)?;
        }
        for id in &composition.add {
            body += &write(id, Compose::Add)?;
        }
        Ok(body)
    }

    /// The statement composing `written`, what a rule wrote of `key` in the encoding `declared`
    /// says, onto `key`'s local as `mode` says: a local in another encoding
    /// (`Entry::stored_and_code_encodings`) is converted into it, combined, and converted back, so
    /// a rule's Multiply means what its author wrote.
    fn write_statement(
        &self,
        key: &AttributeKey,
        declared: &DeclaredEncoding,
        mode: Compose,
        written: &str,
    ) -> Result<String> {
        let local = local_name(key, self.rules)?;
        let operator = match mode {
            Compose::Set => None,
            Compose::Multiply => Some("*"),
            Compose::Add => Some("+"),
        };
        Ok(
            match (self.stored_and_code_encodings(key, declared)?, operator) {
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
            },
        )
    }

    /// `read`, a WGSL expression of `key` as it is stored, in the encoding `declared` says a rule
    /// reads it in.
    fn as_code_reads(
        &self,
        key: &AttributeKey,
        declared: &DeclaredEncoding,
        read: &str,
    ) -> Result<String> {
        match self.stored_and_code_encodings(key, declared)? {
            Some((stored, in_rule)) => converted_wgsl(read, &stored, &in_rule),
            None => Ok(read.to_owned()),
        }
    }

    /// The encodings `key` is stored in and a parameter or a member declaring `declared` reads or
    /// writes it in, when they differ: a role it declares another encoding of
    /// (`role_code_encoding`). `None` where they are one. Per parameter, never one hidden
    /// working encoding: see `305-Every Encoding Declared.md`.
    fn stored_and_code_encodings(
        &self,
        key: &AttributeKey,
        declared: &DeclaredEncoding,
    ) -> Result<Option<(Encoding, Encoding)>> {
        let AttributeKey::Role(role) = key else {
            return Ok(None);
        };
        let stored = role_encoding(*role, self.dimension);
        let view = role_code_encoding(*role, self.dimension, declared)?;
        Ok((stored != view).then_some((stored, view)))
    }

    /// A constraint's writes, each composed in sequence onto the previous constraints', and the
    /// attributes they write.
    fn assign_outputs(
        &self,
        id: &UiNodePath,
        kind: SimulationRole,
        output: &Called,
    ) -> Result<(String, Vec<AttributeKey>)> {
        let rule = self.rule(id)?;
        let mut body = String::new();
        let mut written = Vec::new();
        for (key, member) in stage_written_members(rule.declared(), kind) {
            if self.plan.attribute(&key).is_err() {
                continue;
            }
            let value = self.written_value(id, kind, &member, output)?;
            body += &output.when_passed(self.write_statement(
                &key,
                &member.encoding,
                member.compose,
                &value,
            )?);
            written.push(key);
        }
        Ok((body, written))
    }

    /// The WGSL arguments `stage` of `rule`, the `index`-th, is called with: its particle's fields
    /// read from the locals, its random state `rng`, its neighbours' sum; and inside a traversal
    /// of `neighbors`, the neighbour's fields.
    fn stage_arguments(
        &self,
        rule: &RuleInstance,
        stage: &Stage,
        index: usize,
        rng: &str,
        neighbors: Option<&NeighborReads>,
    ) -> Result<Vec<String>> {
        (stage.parameters.iter())
            .map(|parameter| match parameter {
                StageParameter::Field {
                    field,
                    of: Whose::Own,
                    encoding,
                } => self.own_field_wgsl(rule, field, encoding),
                StageParameter::Field {
                    field,
                    of: Whose::Other,
                    encoding,
                } => {
                    let neighbors = neighbors
                        .internal_context("a neighbour's field read outside a traversal")?;
                    self.neighbor_field_wgsl(rule, field, encoding, neighbors)
                }
                StageParameter::Rng => Ok(format!("&{rng}")),
                StageParameter::StepDuration => Ok(self.frame_delta_wgsl.to_owned()),
                StageParameter::ParticleShape => Ok(format!("{}u", self.shape.index())),
                // Summed by the traversal.
                StageParameter::NeighborSum => Ok(format!("neighbors{index}")),
            })
            .collect()
    }

    /// Calls `id`'s stage `kind` with its parameters read from the locals, binds its result, and
    /// for a stage its rule's filter decides, whether the particle passed it.
    fn call(&self, id: &UiNodePath, kind: SimulationRole, body: &mut String) -> Result<Called> {
        let rule = self.rule(id)?;
        let (index, part) = self.part(id)?;
        let stage = rule
            .reflected
            .stage(kind)
            .with_internal_context(|| format!("{id} has no stage {}", kind))?;
        let function = &stage.function_name;
        let (rng, seed) = self.random_state(id, stage, *index);
        let arguments = self.stage_arguments(rule, stage, *index, &rng, None)?;
        let output = format!("result{index}_{function}");
        body.push_str(&seed);
        body.push_str(&self.set_lifted_positions_wgsl(id, stage)?);
        body.push_str(&format!(
            "    let {output} = {}({});\n",
            self.written.part_item(part, function)?,
            arguments.join(", ")
        ));
        let passes = match self.filter_test(rule, kind)? {
            Some(test) => {
                let passes = format!("passes{index}_{function}");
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

    /// The statements evaluating the functions lifted into the inputs of the rule `id` that its
    /// `stage` reads, at the particle's position as it is now. An unsupported error in a kernel
    /// running no particle.
    fn set_lifted_positions_wgsl(&self, id: &UiNodePath, stage: &Stage) -> Result<String> {
        let parts = (self.lifts.get(id).into_iter().flatten())
            .filter(|(slot, _)| stage.reads.contains(slot))
            .map(|(_, part)| part)
            .collect::<Vec<_>>();
        if parts.is_empty() {
            return Ok(String::new());
        }
        let position = (self.particle_position.as_ref()).ok_or_else(|| {
            unsupported_error!("a function wired into an input a spawner's emission reads")
                .attach(id.clone())
        })?;
        (parts.iter())
            .map(|part| {
                Ok(format!(
                    "    {}({position});\n",
                    self.written.part_item(part, SET_LIFTED_POSITION)?
                ))
            })
            .collect()
    }

    /// Whether a particle passes `rule`'s filter for its stage `kind`, as a WGSL boolean over the
    /// locals: of one of its sources - besides on `init`, which joins only their births - and
    /// its condition holding. `None` when every particle passes.
    fn filter_test(&self, rule: &RuleInstance, kind: SimulationRole) -> Result<Option<String>> {
        if !is_filtered(kind) {
            return Ok(None);
        }
        let mut tests = Vec::new();
        if kind != SimulationRole::Init && !rule.filter.sources.is_empty() {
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

    /// The particle's `field`, read from its local, in the encoding `declared` says `rule` reads
    /// it in.
    fn own_field_wgsl(
        &self,
        rule: &RuleInstance,
        field: &Field,
        declared: &DeclaredEncoding,
    ) -> Result<String> {
        match field {
            Field::Force => Ok("force".to_owned()),
            Field::Role(_) | Field::Derived(_) | Field::SizePart(_) | Field::Custom(_) => {
                let key = (attribute_key(&rule.id, field))
                    .internal_context("every field but `force` is an attribute")?;
                let read = self.attribute_read_wgsl(&key)?;
                self.as_code_reads(&key, declared, &read)
            }
        }
    }

    /// The random state `id`'s `stage`, of the `index`-th part, is called with, and the statement
    /// declaring and seeding it, empty for a stage drawing none.
    fn random_state(&self, id: &UiNodePath, stage: &Stage, index: usize) -> (String, String) {
        let function = &stage.function_name;
        let rng = format!("rng{index}_{function}");
        let seed = if stage.takes_rng() {
            random_seed_wgsl(id, function, &rng, self.random_seed)
        } else {
            String::new()
        };
        (rng, seed)
    }

    /// What `id`'s stage `kind` writes.
    fn stage_output(&self, id: &UiNodePath, kind: SimulationRole) -> Result<&StageOutput> {
        (self.rule(id)?.reflected.stage(kind))
            .and_then(|stage| stage.output.as_ref())
            .with_internal_context(|| format!("{id}'s {kind} returns nothing"))
    }

    /// What `id`'s stage `kind`, called as `output`, wrote of its `member`, as a WGSL expression:
    /// its result, or a member of the struct it returned. What it writes is its declaration's
    /// (`RuleDeclaration::written_members`); only the struct its code returns is its reflection's.
    fn written_value(
        &self,
        id: &UiNodePath,
        kind: SimulationRole,
        member: &StageMember,
        output: &Called,
    ) -> Result<String> {
        let (_, part) = self.part(id)?;
        Ok(match &self.stage_output(id, kind)?.struct_name {
            None => output.result.clone(),
            Some(struct_name) => format!(
                "{}.{}",
                output.result,
                self.written.part_member(part, struct_name, &member.name)?
            ),
        })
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

/// `value`, a WGSL expression of `from`, as one of `to`, of its ValueType: converted where they
/// differ - a colour's space and alpha, an angle's unit - by the runtime's functions, which every
/// kernel's prelude declares (`encoding_conversion_wgsl`), as an image's texels are.
fn converted_wgsl(value: &str, from: &Encoding, to: &Encoding) -> Result<String> {
    EncodingConversion::between(from, to)?.wgsl(value)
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

fn writer_ids(composition: &Composition, kind: SimulationRole) -> Vec<UiNodePath> {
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

/// Whether a kernel holds `attribute` in a local while it runs: every attribute but a derived
/// one, read as its parts' product.
fn has_local(attribute: &super::Attribute) -> bool {
    !matches!(attribute.key, AttributeKey::Derived(_))
}

#[cfg(test)]
mod tests;
