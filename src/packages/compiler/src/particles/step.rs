//! A step's update - its kernels' passes wired to the attributes' buffers and to the grids they
//! traverse - and what wires a kernel's pass, shared by a fixed population's callee and a pool's.

use super::grid::{Alive, BuiltGrid, GridParticles, Sizes, build_grid};
use super::kernels::{BoundInput, Kernel, PLACEMENT, STEP, UpdateKernels, UpdatePart};
use super::{
    AttributeKey, Derived, ParticleSystemPlan, PerGrid, RuleInstance, Storage, SystemSource,
    attribute_stored,
};
use crate::gpu_helpers::{HirAllInOneComputePass, LeafName, UniformFields};
use crate::hir_graph::HirGraph;
use crate::ir::*;
use crate::pin::{OutputPin, OutputPins, TypedAtConstruction};
use runtime::UiNodePath;
use runtime::buffer_element_size_in_bytes;
use runtime::operations::prelude::*;
use slots::{
    ClockRole, Encoding, Form, InheritedRole, InputSlot, Interface, Role, SlotId,
};
use std::collections::HashMap;
use std::num::NonZeroUsize;
use utils::{OptionExt, Result, ResultExt};

/// Whether `pass` takes the `parameters` uniform's field `name` - the step's duration, `dt`: the
/// composed kernel drops the uniform where no stage reads it.
pub(super) fn takes_field(pass: &HirAllInOneComputePass, name: &str) -> bool {
    (pass.input_pins().iter()).any(|pin| pin.name() == name)
}

/// What the kernels of a system of `rules` seed their random streams with, when one of them draws
/// random numbers: the step index and the placement.
pub(super) fn random_seed_roles(rules: &[RuleInstance]) -> Vec<InheritedRole> {
    if rules.iter().any(|rule| rule.reflected.draws_random()) {
        vec![
            InheritedRole::Clock(ClockRole::StepIndex),
            InheritedRole::Placement,
        ]
    } else {
        Vec::new()
    }
}

/// Connects each `parameters` field `pass` seeds random streams with - [`STEP`] and
/// [`PLACEMENT`] - to what `producer_of` gives for the role it plays, which decides how the
/// value narrows to the field's `u32` (`Narrowing::for_role`): a step index wraps, a placement
/// folds.
pub(super) fn connect_random_seeds(
    pass: &mut HirAllInOneComputePass,
    producer_of: impl Fn(&InheritedRole) -> Option<OutputPin<TypedAtConstruction>>,
) -> Result<()> {
    for (field, role) in [
        (STEP, InheritedRole::Clock(ClockRole::StepIndex)),
        (PLACEMENT, InheritedRole::Placement),
    ] {
        if !takes_field(pass, field) {
            continue;
        }
        let producer = producer_of(&role).with_internal_context(|| {
            format!("a particle kernel reads the {role} it is not given")
        })?;
        pass.declare_uniform_field(
            field,
            Encoding::Integer,
            Some(Role::Inherited(role)),
        )?;
        pass.input_pin(field)?.connect(producer)?;
    }
    Ok(())
}

/// The binding of the buffer of `key` in `kernel`.
pub(super) fn binding_of<'a>(kernel: &'a Kernel, key: &AttributeKey) -> Result<&'a str> {
    (kernel.attribute_bindings.iter())
        .find(|(bound, _)| bound == key)
        .map(|(_, name)| name.as_str())
        .with_internal_context(|| format!("the kernel binds no buffer of {key:?}"))
}

/// The current buffer of each stored attribute a step binds, by attribute.
pub(super) type AttributeBuffers = HashMap<AttributeKey, OutputPin<TypedAtConstruction>>;

/// The buffer of `key` in `attributes`.
pub(super) fn attribute_buffer(
    attributes: &AttributeBuffers,
    key: &AttributeKey,
) -> Result<OutputPin<TypedAtConstruction>> {
    (attributes.get(key))
        .cloned()
        .with_internal_context(|| format!("{key:?} has no buffer"))
}

/// Adds a step's update, the passes of `kernels` in order: each made by `new_pass`, which wires
/// what is its own - its dispatch, its inputs, a pool's lists - then wired to the buffers in
/// `attributes`, which then hold what it wrote, and to the grid it traverses, built once a step
/// of the particles `alive` gives. Returns the last pass.
pub(super) fn add_update(
    graph: &mut HirGraph,
    (source, plan): (&SystemSource, &ParticleSystemPlan),
    kernels: &UpdateKernels,
    rule_arguments: &RuleArguments,
    (attributes, alive): (&mut AttributeBuffers, &Alive),
    mut new_pass: impl FnMut(&mut HirGraph, &Kernel, UpdatePart) -> Result<HirAllInOneComputePass>,
) -> Result<OutputPins> {
    // The constraints' passes share the grid the first of them builds, its cells as the
    // prediction left the particles, each particle walking the cells around the one it was
    // sorted into (`GRID_SORTED_POSITIONS`): one a pass moves into another cell meets its new
    // neighbours only at the next step's grid, and they meet it only then too. Standard in
    // position-based dynamics, where a pass moves particles little; a grid per pass would
    // multiply the sort's cost by the passes.
    let mut grids: PerGrid<Option<BuiltGrid>> = PerGrid::default();
    // Wired alike but for what the pass before wrote: made once, its shader reflected once.
    let mut intermediate_constraints: Option<HirAllInOneComputePass> = None;
    let mut last = None;
    for (part, kernel) in kernels.passes() {
        let mut pass = match (part, &intermediate_constraints) {
            (UpdatePart::IntermediateConstraints, Some(made)) => made.clone(),
            _ => {
                let pass = new_pass(graph, kernel, part)?;
                if part == UpdatePart::IntermediateConstraints {
                    intermediate_constraints = Some(pass.clone());
                }
                pass
            }
        };
        for (key, binding) in &kernel.attribute_bindings {
            kernel.connect_array(&mut pass, binding, attribute_buffer(attributes, key)?)?;
        }
        let grid = match part.grid(plan) {
            Some((kind, traversed)) => {
                let built = grids.get_mut(kind);
                if built.is_none() {
                    let particles = GridParticles {
                        neighbor_reads: (traversed.reads.iter())
                            .map(|key| {
                                Ok((
                                    key.clone(),
                                    plan.attribute(key)?.encoding,
                                    attribute_buffer(attributes, key)?,
                                ))
                            })
                            .collect::<Result<_>>()?,
                        alive: alive.clone(),
                        sizes: sizes(plan, alive),
                    };
                    *built = Some(build_grid(
                        graph,
                        source,
                        traversed,
                        rule_arguments,
                        particles,
                    )?);
                }
                let grid = built.as_mut().internal_context("a grid just built")?;
                connect_grid(graph, plan, grid, (kernel, part), &mut pass)?;
                Some(grid)
            }
            None => None,
        };
        let written = graph.add_node(pass);
        rebind_written(plan, kernel, &written, attributes, grid)?;
        last = Some(written);
    }
    last.internal_context("an update of no pass")
}

/// How the particles' sizes change, of which `alive` gives the living ones.
fn sizes(plan: &ParticleSystemPlan, alive: &Alive) -> Sizes {
    let storages = (Derived::Size.parts()).map(|part| {
        plan.attribute(&part)
            .map_or(Storage::Folded, |part| part.storage)
    });
    if storages.iter().all(|storage| *storage == Storage::Folded) {
        return Sizes::Folded;
    }
    match alive {
        Alive::Rows(_) if !storages.contains(&Storage::ReadWrite) => Sizes::GivenOnce,
        Alive::Rows(_) | Alive::List { .. } => Sizes::Changing,
    }
}

/// Wires `pass`, dispatching `kernel`, the update's `part`, to `grid`, and to a fresh copy of each
/// attribute it writes for the next pass to read of its neighbours
/// (`Kernel::next_neighbor_bindings`).
fn connect_grid(
    graph: &mut HirGraph,
    plan: &ParticleSystemPlan,
    grid: &BuiltGrid,
    (kernel, part): (&Kernel, UpdatePart),
    pass: &mut HirAllInOneComputePass,
) -> Result<()> {
    grid.connect(pass, kernel, part.is_after_the_cut())?;
    // Written up to the count: no need to clear them.
    for (key, name) in &kernel.next_neighbor_bindings {
        let next = HirUninitializedBuffer::new(
            attribute_stored(plan.attribute(key)?.encoding)?,
            BufferLengthSlot::like(grid.copy(key)?.clone())?,
        )?;
        pass.input_pin(name)?.connect(graph.add_node(next))?;
    }
    Ok(())
}

/// Makes what `written`, dispatching `kernel`, wrote the buffers the next pass reads: in
/// `attributes`, and in `grid`, the grid it traversed, the copies it wrote for the next pass.
fn rebind_written(
    plan: &ParticleSystemPlan,
    kernel: &Kernel,
    written: &OutputPins,
    attributes: &mut AttributeBuffers,
    grid: Option<&mut BuiltGrid>,
) -> Result<()> {
    for attribute in &plan.attributes {
        if attribute.storage == Storage::ReadWrite {
            let binding = binding_of(kernel, &attribute.key)?;
            attributes.insert(attribute.key.clone(), written.output_pin_named(binding)?);
        }
    }
    if let Some(grid) = grid {
        for (key, name) in &kernel.next_neighbor_bindings {
            grid.set_copy(key, written.output_pin_named(name)?)?;
        }
    }
    Ok(())
}

/// What an argument of a system's callee feeds: the run-time input `slot` of the rule placed by
/// `rule` - or, for a function wired into it, its leaf `leaf`.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct RuleArgumentOwner {
    pub rule: UiNodePath,
    pub slot: SlotId,
    pub leaf: Option<LeafName>,
}

/// An argument of a system's call feeding its rules: its slot, what it feeds and what feeds it.
#[derive(Clone, Debug)]
pub(super) struct RuleArgument {
    pub slot: InputSlot,
    pub owner: RuleArgumentOwner,
    pub producer: OutputPin<TypedAtConstruction>,
}

/// Each parameter of a callee of `interface`, `positional` its positional parameters in order, by
/// its slot.
pub(super) fn parameters_by_slot(
    interface: &Interface,
    positional: Vec<OutputPin<TypedAtConstruction>>,
) -> HashMap<SlotId, OutputPin<TypedAtConstruction>> {
    (interface.positional_inputs())
        .map(|input| input.contract.id.clone())
        .zip(positional)
        .collect()
}

/// The parameter of slot `id` among `parameters`.
pub(super) fn parameter(
    parameters: &HashMap<SlotId, OutputPin<TypedAtConstruction>>,
    id: &str,
) -> Result<OutputPin<TypedAtConstruction>> {
    (parameters.get(&SlotId::new(id)?))
        .cloned()
        .with_internal_context(|| format!("a system's callee takes no argument `{id}`"))
}

/// Each of `rule_arguments` by what it feeds, from the parameter of its slot among `parameters`,
/// a callee's by its slot.
pub(super) fn rule_arguments_from(
    rule_arguments: &[RuleArgument],
    parameters: &HashMap<SlotId, OutputPin<TypedAtConstruction>>,
) -> Result<RuleArguments> {
    (rule_arguments.iter())
        .map(|argument| {
            let id = &argument.slot.contract.id;
            let parameter = (parameters.get(id))
                .with_internal_context(|| format!("a system's callee takes no argument `{id}`"))?;
            Ok((argument.owner.clone(), parameter.clone()))
        })
        .collect()
}

/// The call's argument for each rule's run-time input, or leaf of the function wired into one.
pub(super) type RuleArguments = HashMap<RuleArgumentOwner, OutputPin<TypedAtConstruction>>;

/// What feeds `input`: the call's argument for its rule's input, or for its leaf.
pub(super) fn rule_argument(
    rule_arguments: &RuleArguments,
    input: &BoundInput,
) -> Result<OutputPin<TypedAtConstruction>> {
    (rule_arguments.get(&input.owner))
        .cloned()
        .with_internal_context(|| {
            format!(
                "no argument for the input `{}` of the rule {}",
                input.owner.slot, input.owner.rule
            )
        })
}

/// A duration as a number of seconds, what a kernel's `dt` holds.
pub(super) fn seconds(
    graph: &mut HirGraph,
    duration: OutputPin<TypedAtConstruction>,
) -> Result<OutputPin<DtyNumber>> {
    let mut in_seconds = HirConvertTo::<DtyNumber>::as_a_wire_reads(DataType::DURATION)?;
    in_seconds.input.connect(duration)?;
    Ok(graph.add_node(in_seconds))
}

/// A buffer state of `encoding`'s elements, seeded by `seed`, called with `arguments`, together
/// with the states `seeded_together_with` (`StateSpecOfEncoding::seeded_together_with`).
pub(super) fn buffer_state(
    id: StateId,
    encoding: Encoding,
    seed: HirGraph,
    arguments: &[(String, OutputPin<TypedAtConstruction>)],
    seeded_together_with: &[StateId],
) -> Result<StateSpecOfEncoding> {
    // TODO(Particles) a 3D system's `vec3` attributes: a storage array of them is padded, which no
    // buffer stores (`reflect_storage_element`).
    buffer_element_size_in_bytes(&attribute_stored(encoding)?)
        .context("a particle attribute in a state")?;
    let arguments = arguments.iter().map(|(_, pin)| pin.clone()).collect();
    // One step back is all the update reads.
    let depth = NonZeroUsize::MIN;
    Ok(
        StateSpecOfEncoding::with_seed_arguments(id, depth, encoding, Form::List, seed, arguments)
            .seeded_together_with(seeded_together_with),
    )
}
