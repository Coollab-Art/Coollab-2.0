use super::{
    BIRTHS_PRESIZED, BoundInput, CalledStages, FRAME_START, GROWN_BY, InputBinding, PLACEMENT,
    Purpose, ROW_COUNT, STEP, UpdatePart, called_stages, parameters_wgsl, reads_input,
    run_time_inputs, uniform_input,
};
use crate::gpu_helpers::{LeafBinding, LeafBindingKind};
use crate::particles::bindings::{Access, Bindings};
use crate::particles::generated::{RuleInputKind, rule_prelude_wgsl};
use crate::particles::grid::{GRID_BINDINGS, GRID_SORTED_POSITIONS, grid_functions_wgsl};
use crate::particles::rule_functions::rule_leaf_names;
use crate::particles::step::RuleArgumentOwner;
use crate::particles::system_plan::stage_written_members;
use crate::particles::{
    AttributeKey, Dimension, GridPlan, ParticleSystemPlan, RuleInstance, SimulationRole, Storage,
    SystemSource, attribute_wgsl_type,
};
use crate::uniform_field::wgsl_type_of;
use slots::{ElementRole, Encoding};
use std::collections::HashSet;
use utils::{OptionExt, Result, internal_error, unsupported_error};

/// The prelude, declaring every binding of the kernel, and what each stands for.
pub(super) fn kernel_interface(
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
    // It begins with its imports, so it comes first. Its conversions also convert an attribute
    // between its storage and a rule's view of it (`converted_wgsl`).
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
    let mut rows = Vec::new();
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
                            LeafBindingKind::Field { takes, encoding } => {
                                fields += &format!("    {name}: {},\n", wgsl_type_of(encoding)?);
                                InputBinding::Uniform {
                                    stored_as: Some((takes, *encoding)),
                                }
                            }
                            LeafBindingKind::Texture { accepts, span } => {
                                textures.push(name.clone());
                                hardware_samplers.extend(span.samplers().cloned());
                                for (field, ty) in span.fields() {
                                    fields += &format!("    {field}: {ty},\n");
                                }
                                InputBinding::Texture {
                                    accepts: accepts.clone(),
                                    span,
                                }
                            }
                            LeafBindingKind::Rows { layout, space } => {
                                rows.push(name.clone());
                                InputBinding::Rows {
                                    layout: layout.clone(),
                                    space_holder: space.map(|space| RuleArgumentOwner {
                                        rule: rule.id.clone(),
                                        slot: slot.clone(),
                                        leaf: Some(space.name.clone()),
                                    }),
                                }
                            }
                            LeafBindingKind::ConversionFlags { .. } => {
                                return Err(unsupported_error!(
                                    "a particle rule reading an image whose encoding is known only at runtime in a space chosen at runtime"
                                ));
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
                    bound_inputs.push(uniform_input(
                        index,
                        &rule.id,
                        input,
                        source.dimension,
                        &mut fields,
                    )?);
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
    super::pool::declare_pool_bindings(purpose, plan, &mut bindings)?;
    for name in &rows {
        bindings.array(Access::Read, name, "u32");
    }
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
/// role's encoding, else the attribute's.
pub(super) fn column_encoding(
    key: &AttributeKey,
    plan: &ParticleSystemPlan,
    dimension: Dimension,
) -> Result<Encoding> {
    Ok(match key {
        AttributeKey::Role(role) => role.stored_encoding(dimension),
        AttributeKey::Column(_)
        | AttributeKey::Custom(..)
        | AttributeKey::Source
        | AttributeKey::SizePart(_)
        | AttributeKey::Derived(_) => plan.attribute(key)?.encoding,
    })
}

pub(super) struct KernelInterface {
    pub(super) prelude: String,
    /// The duration of the step, as a stage's parameter playing `frame_delta` is passed it.
    pub(super) frame_delta_wgsl: &'static str,
    pub(super) bound_inputs: Vec<BoundInput>,
    pub(super) attribute_bindings: Vec<(AttributeKey, String)>,
    pub(super) neighbor_bindings: Vec<(AttributeKey, String)>,
    pub(super) next_neighbor_bindings: Vec<(AttributeKey, String)>,
    pub(super) column_bindings: Vec<(AttributeKey, String)>,
}

/// The entry point's local holding `key` while a particle is updated, and what its bindings are
/// named after: a custom attribute's is named by its rule's index, apart from the stage results
/// (`Entry::call`). A derived attribute has no local: it is read as its parts' product
/// (`Entry::attribute_read_wgsl`).
pub(super) fn local_name(key: &AttributeKey, rules: &[&RuleInstance]) -> Result<String> {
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
pub(super) fn attribute_binding(key: &AttributeKey, rules: &[&RuleInstance]) -> Result<String> {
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
pub(in crate::particles) fn role_binding(role: ElementRole) -> String {
    format!("attribute_{}", role.slot_id())
}

/// The binding of the column of a Table giving its particles `key`, which a seeding or a spawning
/// kernel reads.
fn column_binding(key: &AttributeKey, rules: &[&RuleInstance]) -> Result<String> {
    Ok(format!("table_{}", local_name(key, rules)?))
}
