use super::output_reader::OutputReader;
use super::reflected::{
    CustomAttribute, Field, NeighborReach, NeighborSum, Neighbors, Stage, StageParameter,
};
use super::rule::drive_toggle_id;
use crate::particles::generated::{rule_prelude_wgsl, slot_functions_wgsl};
use crate::particles::taint::{StageReach, slots_reaching_result};
use crate::particles::{Dimension, ParticleRuleSource, RoleOptions, RuleOutput};
use crate::shader_interface::{
    CallElsewhere, called_functions, calls_elsewhere, calls_elsewhere_error,
};
use crate::wgsl_composer::{CodeEnvironment, PartNames, WgslComposer};
use naga::common::wgsl::TypeContext;
use naga::{Function, Handle, Module, Scalar, ScalarKind, Type, TypeInner};
use slots::{Condition, ElementRole, InputSlot, SimulationRole, SlotId, ValueType, Whose};
use std::collections::{HashMap, HashSet};
use strum::IntoEnumIterator;
use utils::{OptionExt, Result, ResultExt, user_error};

/// What reflecting the code in one dimension found.
pub(super) struct CodeReflection {
    pub(super) stages: Vec<Stage>,
    /// Per authored input, in order.
    pub(super) slot_uses: Vec<SlotUse>,
    pub(super) attributes: Vec<CustomAttribute>,
    pub(super) neighbors: Option<Neighbors>,
}

pub(super) fn reflect_code(
    source: &ParticleRuleSource,
    inputs: &[InputSlot],
    dimension: Dimension,
) -> Result<CodeReflection> {
    // The inputs' functions after the code, so its lines stay the file's.
    let part_wgsl = format!(
        "{}\n{}",
        source.wgsl,
        slot_functions_wgsl(inputs, dimension)?
    );
    // Composed as a kernel composes it.
    // TODO(Particles) Reflection parses the whole prelude, the encoding and value conversions'
    // bodies included, for each rule and dimension, where declarations would do: a prelude of
    // stubs of the same signatures, kept in step with the real one by a test comparing their
    // declared names and types.
    let (composer, part) = {
        let mut composer = WgslComposer::new(rule_prelude_wgsl())?;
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
    let slot_functions: HashMap<Handle<Function>, usize> = (inputs.iter().enumerate())
        .filter_map(|(slot, input)| {
            let function = part.find_function(input.contract.id.as_str())?;
            Some((function.handle(), slot))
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
        stage.reads = stage_reads(module, function, inputs, &slot_functions);
        verify_bounds_declared(
            module,
            &part,
            handle,
            &stage,
            inputs,
            &slot_functions,
            source,
        )?;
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

/// Errs where the output function `handle`, its stage `stage`, calls an image input - a function
/// of a 2D position, which a bake of what is wired there covers part of the frame of - away from
/// the position of the particle it runs on, but the input declares no `bounds`. Its position's
/// leading components (`position.xy`) are that position.
fn verify_bounds_declared(
    module: &Module,
    part: &PartNames,
    handle: Handle<Function>,
    stage: &Stage,
    inputs: &[InputSlot],
    slot_functions: &HashMap<Handle<Function>, usize>,
    source: &ParticleRuleSource,
) -> Result<()> {
    let point_parts = (stage.parameters.iter())
        .map(|parameter| {
            matches!(
                parameter,
                StageParameter::Field {
                    field: Field::Role(ElementRole::Position),
                    of: Whose::Own,
                    ..
                }
            )
            .then_some(0)
        })
        .collect::<Vec<_>>();
    let named = (slot_functions.iter())
        .filter(|(_, slot)| inputs[**slot].contract.slot_type().is_image())
        .map(|(function, slot)| (*function, inputs[*slot].contract.id.as_str().to_owned()))
        .collect();
    for CallElsewhere { input, function } in calls_elsewhere(module, handle, &point_parts, &named) {
        let declares = (source.declared_inputs.iter())
            .find(|declared| declared.id.as_str() == input)
            .is_some_and(|declared| declared.bounds.is_some());
        if !declares {
            let written_in = part.written_name_of(&function).unwrap_or(&function);
            return Err(calls_elsewhere_error(&input, written_in));
        }
    }
    Ok(())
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

/// The inputs `function` reads, itself or through a helper: those whose function it calls, each
/// by its index in `inputs` (`slot_functions`).
fn stage_reads(
    module: &Module,
    function: &Function,
    inputs: &[InputSlot],
    slot_functions: &HashMap<Handle<Function>, usize>,
) -> HashSet<SlotId> {
    (called_functions(module, function).iter())
        .filter_map(|called| inputs.get(*slot_functions.get(called)?))
        .map(|input| input.contract.id.clone())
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

/// What a slot reaches, over the stages.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum SlotUse {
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
    pub(super) fn union(&self, other: &SlotUse) -> SlotUse {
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
    pub(super) fn condition(&self) -> Option<Condition> {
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

/// What a WGSL function names itself, for an error.
fn function_label(function: &Function) -> String {
    function.name.clone().unwrap_or_default()
}
