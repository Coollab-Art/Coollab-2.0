//! The WGSL of a particle system's kernels, composed with [`WgslComposer`] from its rules and its
//! [`ParticleSystemPlan`]: a prelude declaring the parameters uniform and one storage buffer per
//! stored attribute, one part per rule instance - composed in the system's dimension, which names
//! the ValueType families - and an entry point running one particle per invocation.

use super::bindings::{Bindings, declare_and_connect_array, declare_elements};
use super::generated::{
    RANDOM_MODULE, RandomSeed, SlotBinding, parameter_stored_as, slot_bound_functions_wgsl,
    uniform_parameter_wgsl_type,
};
use super::is_filtered;
use super::rule_functions::{FunctionRead, RuleFunction, rule_leaf_names};
use super::step::RuleArgumentOwner;
use super::system_plan::sorted;
use super::{
    AttributeKey, Birth, Dimension, GridKind, GridPlan, Mode, ParticleSystemPlan, RuleInstance,
    SimulationRole, SpawnSource, Stage, SystemSource,
};
use crate::gpu_helpers::{
    HirAllInOneComputePass, ImageSpanNames, TextureReads, UniformFields, bind_image_span,
};
use crate::hir_graph::HirGraph;
use crate::ir::{RowLayout, parameter_wgsl_type};
use crate::pin::{InputPinGroup, OutputPin, TypedAtConstruction};
use crate::table::HirPackTable;
use crate::uniform_field::wgsl_type_of_code;
use crate::wgsl_composer::{CodeEnvironment, PartFunction, PartItem, PartNames, WgslComposer};
use runtime::UiNodePath;
use runtime::gpu::encoding_conversion::EncodingConversion;
use runtime::operations::prelude::DtyCount;
use slots::{AcceptedEncodings, ElementRole, Encoding, InputSlot, SlotId, ValueType};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroU32;
use utils::{OptionExt, Result, ResultExt, internal_error};

mod entry;
mod interface;
mod pool;

use entry::{Entry, has_local};
pub(super) use interface::role_binding;
use interface::{attribute_binding, column_encoding, kernel_interface, local_name};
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
    /// wired into one, each of its leaves - a field, or a texture, with how its image spans the
    /// frame.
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
        /// The ValueType the field takes and the encoding it stores, when its WGSL type alone does
        /// not say it: a Bool's `u32`, a Color's `vec4<f32>`, an Enum's option as its number
        /// (`UniformFields::declare_uniform_field_taking`).
        stored_as: Option<(ValueType, Encoding)>,
    },
    /// A texture read as what its input accepts, and what the kernel reads of how its image
    /// spans the frame, named as `span` says (`bind_image_span`).
    Texture {
        accepts: AcceptedEncodings,
        span: ImageSpanNames,
    },
    /// A read-only storage array of a Table's rows packed as `layout` lays them out
    /// (`function_shader::LeafKind::Rows`): fed a Table, which it packs.
    Rows {
        layout: RowLayout,
        /// The leaf holding the `ColorSpace` option its colour members are packed in, where known
        /// only at runtime: another input of the kernel.
        space_holder: Option<RuleArgumentOwner>,
    },
}

impl BoundInput {
    /// Declares what the field stores on the pass `pass` dispatching its kernel, when its WGSL
    /// type alone does not say it, then connects its pin to `value` - a Table's rows packed in
    /// `graph`, for rows, in `space` where known only at runtime; with how it spans the frame, for
    /// an image.
    fn connect(
        &self,
        graph: &mut HirGraph,
        pass: &mut HirAllInOneComputePass,
        value: OutputPin<TypedAtConstruction>,
        space: Option<OutputPin<TypedAtConstruction>>,
    ) -> Result<()> {
        match &self.binding {
            InputBinding::Uniform {
                stored_as: Some((takes, encoding)),
            } => {
                pass.declare_uniform_field_taking(&self.name, *takes, *encoding, None)?;
            }
            InputBinding::Rows { layout, .. } => {
                pass.declare_packed_rows(&self.name)?;
                let rows = HirPackTable::of(layout.clone(), value, space)?;
                return pass.input_pin(&self.name)?.connect(graph.add_node(rows));
            }
            InputBinding::Texture { span, .. } => {
                bind_image_span(graph, pass, value.clone(), span)?;
            }
            InputBinding::Uniform { stored_as: None } => {}
        }
        pass.input_pin(&self.name)?.connect(value)
    }
}

/// Connects each of `inputs`, bound by the kernel `pass` dispatches, to what `argument` gives for
/// it ([`BoundInput::connect`]): rows in the space `argument` gives for their space's holder.
pub fn connect_bound_inputs(
    inputs: &[BoundInput],
    graph: &mut HirGraph,
    pass: &mut HirAllInOneComputePass,
    argument: impl Fn(&BoundInput) -> Result<OutputPin<TypedAtConstruction>>,
) -> Result<()> {
    for input in inputs {
        let space = match &input.binding {
            InputBinding::Rows {
                space_holder: Some(space_holder),
                ..
            } => {
                let holder = (inputs.iter())
                    .find(|holder| holder.owner == *space_holder)
                    .with_internal_context(|| {
                        format!(
                            "no input of the kernel holds the space the rows `{}` are packed in",
                            input.name
                        )
                    })?;
                Some(argument(holder)?)
            }
            InputBinding::Rows {
                space_holder: None, ..
            }
            | InputBinding::Uniform { .. }
            | InputBinding::Texture { .. } => None,
        };
        input.connect(graph, pass, argument(input)?, space)?;
    }
    Ok(())
}

impl Kernel {
    /// Connects what `pass`, dispatching it, binds of the rules' inputs: each to what `argument`
    /// gives for it ([`connect_bound_inputs`]).
    pub fn connect_inputs(
        &self,
        graph: &mut HirGraph,
        pass: &mut HirAllInOneComputePass,
        argument: impl Fn(&BoundInput) -> Result<OutputPin<TypedAtConstruction>>,
    ) -> Result<()> {
        connect_bound_inputs(&self.bound_inputs, graph, pass, argument)
    }

    /// A pass dispatching it, labelled `label`, reading each image the functions wired into its
    /// rules read as they accept it. Its pins are left to connect.
    pub fn unwired_pass(&self, label: &str) -> Result<HirAllInOneComputePass> {
        let reads = (self.bound_inputs.iter())
            .filter_map(|input| match &input.binding {
                InputBinding::Texture { accepts, .. } => {
                    Some((input.name.clone(), accepts.clone()))
                }
                InputBinding::Uniform { .. } | InputBinding::Rows { .. } => None,
            })
            .collect();
        let mut pass = HirAllInOneComputePass::new(&self.wgsl, TextureReads::ByName(reads), &[])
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
    /// The hard constraints on the start positions (`start_constraints`), every rule's forces
    /// summed, the integration, the constraints in order - looped as many times as the system
    /// iterates them - the velocity derived from what they moved, then `evolve`, each attribute's
    /// writes composed as the plan says. A pool's then kills.
    Whole,
    /// The hard constraints on the start positions, the forces and the integration: the
    /// positions the constraint grid is built on.
    Prediction,
    /// A pass of the constraints before the last, over the particles in the grid's order: it
    /// reads its neighbours from the grid's copies as the previous pass left them, and writes what
    /// it changed of them into fresh copies for the next pass (`Kernel::next_neighbor_bindings`),
    /// so every pass reads every neighbour as one state (Jacobi), whatever order the particles run
    /// in.
    IntermediateConstraints,
    /// The last pass of the constraints, the velocity derived from where they left the particle
    /// against where the prediction put it, then `evolve`, then a pool's kills.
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

    /// Whether it runs the constraints on the start positions, the forces and the integration.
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
// Only large where pointers are 64 bits: in a browser the variants are close enough.
#[cfg_attr(
    target_pointer_width = "64",
    expect(
        clippy::large_enum_variant,
        reason = "made once per compile and only borrowed after: its size costs nothing"
    )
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

/// The stages the update's `part` calls, as `UpdatePart` lists them: the neighbour rules'
/// `interact`, the constraints on the start positions, the forces, the constraints and `evolve`.
pub(super) fn update_stages(
    plan: &ParticleSystemPlan,
    part: UpdatePart,
) -> impl Iterator<Item = (UiNodePath, SimulationRole)> + '_ {
    fn only_if(runs: bool, rules: &[UiNodePath]) -> &[UiNodePath] {
        if runs { rules } else { &[] }
    }
    let neighbor_rules = part.grid(plan).map_or(&[][..], |(_, grid)| &grid.rules);
    let start_constraints = only_if(part.predicts(), &plan.start_constraints);
    let forces = only_if(part.predicts(), &plan.forces);
    let constraints = only_if(part.constrains(), &plan.constraints);
    let evolve_order = only_if(part.ends_the_update(), &plan.evolve_order);
    stages(neighbor_rules, SimulationRole::Interact)
        .chain(stages(start_constraints, SimulationRole::Constraint))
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
    dimension: Dimension,
    fields: &mut String,
) -> Result<BoundInput> {
    let name = rule_input_name(rule_index, &input.contract.id);
    *fields += &format!(
        "    {name}: {},\n",
        uniform_parameter_wgsl_type(input, dimension)?
    );
    Ok(BoundInput {
        name,
        owner: RuleArgumentOwner {
            rule: rule.clone(),
            slot: input.contract.id.clone(),
            leaf: None,
        },
        binding: InputBinding::Uniform {
            stored_as: parameter_stored_as(input, dimension)?,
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
    // What the entry point seeds a random state with; compacted away when no stage draws one.
    composer.add_builtin_module(RANDOM_MODULE)?;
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
            composed.push((function.slot.to_string(), PartItem::from(bound)));
        }
        if !lifted_parts.is_empty() {
            lifts.insert(rule.id.clone(), lifted_parts);
        }
        let slot_functions = slot_bound_functions_wgsl(&inputs, source.dimension, |input| {
            let slot = &input.contract.id;
            if composed.iter().any(|(bound, _)| bound == slot.as_str()) {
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
            &rule.declaration.environment(source.dimension)?,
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
            .map(|(key, name)| Ok((key, composed.names().binding(&name)?.to_owned())))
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
            let field =
                |name: &str| Ok(composed.names().member(PARAMETERS_STRUCT, name)?.to_owned());
            let binding = |name: &str| Ok(composed.names().binding(name)?.to_owned());
            let (name, binding) = match input.binding {
                InputBinding::Uniform { .. } => (field(&input.name)?, input.binding),
                InputBinding::Rows { .. } => (binding(&input.name)?, input.binding),
                InputBinding::Texture { accepts, span } => (
                    binding(&input.name)?,
                    InputBinding::Texture {
                        accepts,
                        span: span.written(field, binding)?,
                    },
                ),
            };
            Ok(BoundInput {
                name,
                owner: input.owner,
                binding,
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
        value = wgsl_type_of_code(&function.read.encoding)?,
    );
    let part = composer.add_part(
        &wgsl,
        &[("wired".to_owned(), root.into())],
        &CodeEnvironment::none(),
    )?;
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
        &role.stored_encoding(dimension),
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

/// `value`, a WGSL expression of `from`, as one of `to`, of its ValueType: converted where they
/// differ - a colour's space and alpha, an angle's unit - by the runtime's functions, which every
/// kernel's prelude declares (`encoding_conversion_wgsl`), as an image's texels are.
fn converted_wgsl(value: &str, from: &Encoding, to: &Encoding) -> Result<String> {
    EncodingConversion::between(from, to)?.wgsl(value)
}

#[cfg(test)]
mod tests;
