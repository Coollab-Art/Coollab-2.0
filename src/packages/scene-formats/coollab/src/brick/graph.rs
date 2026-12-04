use super::declaration::{DeclaredOutput, DeclaredOutputKind, DeclaredRuleOutput};
use super::{Brick, BrickOutput, ParsedBrick};
use crate::default_function::{role_default_function, type_default_function};
use compiler::SharedModuleResolver;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirValueFunction, ValueFunctionType};
use compiler::particles::{Dimension, RuleOutput};
use compiler::pin::{InputPin, InputPinGroup};
use scene_format::InlinedOutput;
use slots::{
    BoundTypes, Carrier, DeclaredEncoding, DeclaredFunction, DeclaredInput, DeclaredLeaf,
    DeclaredParameter, DeclaredType, DeclaredValue, DeclaredValueType, ElementRole, InputKind,
    InputSlot, OutputSlot, OutputSlotContract, Produces, Role, SimulationRole, SlotType, ValueRole,
    ValueTypeFamily, Whose, dimension_generic_input_slots,
};
use utils::{Result, ResultExt, unsupported_error, user_error};

impl Brick {
    /// Its functions in the dimension `bound` binds, labelled `scene_name`, each of its inputs a
    /// parameter of the graph - edited from the default it declares, in that dimension - and each
    /// output computed by a function of the graph. Each
    /// input `bound` binds is applied to the function of that type wired into it
    /// (`HirValueFunction::apply_wired`). Built as [`InlinedOutput::FunctionOfRoleInputs`], each is
    /// the function of its role inputs, which are its arguments: no parameter of the graph,
    /// whatever `bound` binds them to. A Brick none of whose outputs a graph wires is an empty
    /// graph.
    pub fn graph(
        &self,
        scene_name: &str,
        bound: &BoundTypes,
        output: InlinedOutput,
    ) -> Result<HirGraph> {
        let mut graph = HirGraph::new();
        let is_argument = |slot: &&InputSlot| {
            output == InlinedOutput::FunctionOfRoleInputs
                && slot.contract.input_kind() == InputKind::Role
        };
        let parameters: Vec<&InputSlot> = (self.inputs.iter())
            .filter(|slot| !is_argument(slot))
            .collect();
        let dimension = bound.dimension();
        let mut functions = Vec::new();
        for function_output in &self.outputs {
            let mut function = function_output.function(dimension).clone();
            function.label = Some(scene_name.to_owned());
            for slot in &parameters {
                let id = &slot.contract.id;
                if let Some(SlotType::Leaf(wired)) = bound.type_of(id) {
                    (function.apply_wired(id.as_str(), wired))
                        .with_context(|| format!("applying what is wired into `{id}`"))?;
                }
            }
            if output == InlinedOutput::FunctionOfRoleInputs {
                function = function.as_function_of_role_inputs()?;
            }
            functions.push((function_output.slot.contract.id.as_str(), function));
        }
        let Some((_, first)) = functions.first_mut() else {
            return Ok(graph);
        };
        // Every function takes the Brick's inputs: the first one's pins type the graph's.
        let mut declared_parameters = Vec::new();
        for slot in parameters {
            let id = slot.contract.id.as_str();
            let mut declared = InputPin::new_typed(id, first.input_pin(id)?.pin_type());
            declared.label = slot.label.clone();
            declared.description = slot.description.clone();
            if let Some(default) = &slot.default {
                let in_dimension = match slot.contract.bound_type(bound)? {
                    SlotType::Leaf(leaf) => default.as_family_member(*leaf.value_type())?,
                    SlotType::Bundle { .. } => default.clone(),
                };
                declared.default = Some(in_dimension);
                declared.editing_spec = slot.editing_spec.clone();
            }
            declared_parameters.push((id, declared));
        }
        for (id, mut declared) in declared_parameters {
            graph.forward_input(&mut declared)?;
            let producer = declared.require_producer()?;
            for (_, function) in &mut functions {
                function.input_pin(id)?.connect(producer.clone())?;
            }
        }
        for (id, function) in functions {
            let computed = graph.add_node(function);
            graph.add_output(id, computed);
        }
        Ok(graph)
    }
}

/// Whether one of `inputs` is an image, which a rule samples through functions a graph does not
/// declare.
pub(super) fn reads_an_image(inputs: &[InputSlot]) -> bool {
    (inputs.iter()).any(|input| input.contract.slot_type().is_image())
}

/// The outputs of `parsed` a graph places, its inputs `declared`, each computed in either
/// dimension.
pub(super) fn brick_outputs(
    parsed: &ParsedBrick,
    declared: &[DeclaredInput],
    reads_an_image: bool,
    modules: &SharedModuleResolver,
) -> Result<Vec<BrickOutput>> {
    if parsed.outputs.is_empty() {
        return Err(user_error!("the Brick declares no output").fix(
            r#"declare the one its code computes, in the json5 block: `outputs: [{id: "main", type: "Number"}]`"#,
        ));
    }
    let plain = (parsed.outputs.iter())
        .filter(|output| matches!(output, DeclaredOutputKind::Plain(_)))
        .count();
    if plain > 1 {
        return Err(
            unsupported_error!("a Brick of {plain} outputs playing no simulation role")
                .fix("declare a single output"),
        );
    }
    let reads = |dimension: Dimension| {
        (declared.iter())
            .map(|input| {
                let in_input = || format!("in input `{}`", input.id);
                let encoding = (input.shader_encoding(dimension)).with_context(in_input)?;
                let form = (input.slot_type(dimension))
                    .with_context(in_input)?
                    .form()
                    .clone();
                let kind = match input.role {
                    Some(_) => InputKind::Role,
                    None => InputKind::Ordinary,
                };
                Ok((input.id.clone(), ValueFunctionType { encoding, form }, kind))
            })
            .collect::<Result<Vec<_>>>()
            .context("in the json5 block")
    };
    let reads_in_two_dimensions = reads(Dimension::Two)?;
    let reads_in_three_dimensions = reads(Dimension::Three)?;
    let mut outputs = Vec::new();
    for output in &parsed.outputs {
        let wired;
        let (declared, simulation) = match output {
            DeclaredOutputKind::Plain(declared) => (declared, None),
            DeclaredOutputKind::PlayingRole(output) => {
                let Some(declared) = wired_as(output, reads_an_image) else {
                    continue;
                };
                wired = declared;
                (&wired, Some(output.output.role))
            }
        };
        let function = |dimension: Dimension, reads: &Vec<_>| {
            let computed_type = (declared.computed_type(dimension))
                .with_context(|| format!("in the output `{}`", declared.id))
                .context("in the json5 block")?;
            HirValueFunction::new(
                parsed.wgsl.clone(),
                declared.id.as_str(),
                computed_type,
                reads.clone(),
                modules.clone(),
                Some(dimension),
            )
            .context("in the wgsl block")
        };
        outputs.push(BrickOutput {
            slot: output_slot(declared, simulation)?,
            in_two_dimensions: function(Dimension::Two, &reads_in_two_dimensions)?,
            in_three_dimensions: function(Dimension::Three, &reads_in_three_dimensions)
                .context("as a 3D placement computes it")?,
        });
    }
    Ok(outputs)
}

/// The slot of the output `declared`, playing the simulation role `simulation` if any: typed in
/// 2D, following the dimension when it names a ValueType without its dimension.
fn output_slot(
    declared: &DeclaredOutput,
    simulation: Option<SimulationRole>,
) -> Result<OutputSlot> {
    let in_output = || format!("in the output `{}`", declared.id);
    let computed_type = (declared.computed_type(Dimension::Two))
        .with_context(in_output)
        .context("in the json5 block")?;
    let follows_dimension = (declared.declared_type.follows_dimension())
        .with_context(in_output)
        .context("in the json5 block")?;
    let mut contract = OutputSlotContract::new(
        declared.id.clone(),
        computed_type.leaf_type(),
        Produces::Fixed(computed_type.encoding),
    );
    if let Some(part) = declared.role {
        contract = contract.with_role(Role::Archetype(part.part()));
    }
    if let Some(role) = simulation {
        contract = contract.with_role(Role::Simulation(role));
    }
    let mut slot = OutputSlot::new(contract);
    if let Some(leaf) = slot.contract.leaf_mut() {
        leaf.carrier = Carrier::Code;
        leaf.follows_dimension = follows_dimension;
    }
    slot.label = declared.label.clone();
    Ok(slot)
}

/// The output a graph places for `output`: a value, or a function of the position, when it reads
/// nothing else and returns one value a graph holds - a force a vector field, following the
/// dimension. `None` - no pin - for a role whose answer means nothing on a wire (a count, a
/// verdict, a birth's or a neighbour's share), for another function, and for a Brick reading an
/// image, which a rule samples through functions a graph does not declare.
// TODO(Particles) A pin for a bundle (an `init` writing several members), an output reading the
// age, an attribute or the rng, once a graph can give them.
pub(super) fn wired_as(
    output: &DeclaredRuleOutput,
    reads_an_image: bool,
) -> Option<DeclaredOutput> {
    let means_something_on_a_wire = match output.output.role {
        SimulationRole::Init
        | SimulationRole::Force
        | SimulationRole::Constraint
        | SimulationRole::Evolve => true,
        SimulationRole::EmitCount
        | SimulationRole::Ended
        | SimulationRole::Kill
        | SimulationRole::Spawn
        | SimulationRole::Interact => false,
    };
    if !means_something_on_a_wire || reads_an_image {
        return None;
    }
    let (declared_type, encoding) = vector_field_declaration(&output.output)?;
    Some(DeclaredOutput {
        id: output.output.id.clone(),
        label: output.label.clone(),
        declared_type,
        role: None,
        encoding,
    })
}

/// The type of `output` as a graph holds it, a ValueType of a dimension named without it, and the
/// encoding declared beside it: a value, or a function of the position, when it reads nothing
/// else and returns one value a graph holds; `None` otherwise.
fn vector_field_declaration(output: &RuleOutput) -> Option<(DeclaredType, DeclaredEncoding)> {
    let members = output.function.returned_members(output.role);
    let [member] = &*members else {
        return None;
    };
    let returned = member.role.value_type_in(Dimension::Two)?;
    let returned = DeclaredLeaf {
        value_type: match returned.family() {
            Some((family, _)) => DeclaredValueType::Family(family),
            None => DeclaredValueType::Exact(returned),
        },
        ..DeclaredLeaf::single(returned)
    };
    let mut parameters = Vec::new();
    for parameter in &output.function.parameters {
        let is_the_position = parameter.role == ValueRole::Element(ElementRole::Position)
            && parameter.of == Whose::Own;
        if !is_the_position {
            return None;
        }
        parameters.push(DeclaredParameter {
            id: parameter.id.as_str().to_owned(),
            value_type: DeclaredValueType::Family(ValueTypeFamily::Position),
        });
    }
    if parameters.is_empty() {
        return Some((DeclaredType::Value(returned), member.encoding));
    }
    let function = DeclaredFunction {
        parameters,
        returns: DeclaredValue {
            declared_leaf: returned,
            encoding: member.encoding,
        },
    };
    Some((
        DeclaredType::Function(function),
        DeclaredEncoding::default(),
    ))
}

/// The inputs `declared` as a graph reads them, following the dimension
/// (`dimension_generic_input_slots`): each read by its code's calls, a function input's and a
/// role input's default function the one it declares, else its type's.
pub(super) fn graph_inputs(declared: &[DeclaredInput]) -> Result<Vec<InputSlot>> {
    let slots = dimension_generic_input_slots(declared).context("in the json5 block")?;
    (slots.into_iter())
        .map(|mut slot| {
            if let Some(leaf) = slot.contract.leaf_mut() {
                leaf.carrier = Carrier::Code;
            }
            if slot.default_function.is_none()
                && let Some(leaf) = slot.contract.leaf()
            {
                slot.default_function = if slot.contract.input_kind() == InputKind::Role {
                    role_default_function(&leaf.slot_type)?
                } else {
                    type_default_function(&leaf.slot_type)?
                };
            }
            Ok(slot)
        })
        .collect()
}
