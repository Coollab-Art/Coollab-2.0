use super::declaration::{DeclaredOutput, DeclaredOutputKind, DeclaredRuleOutput};
use super::generics::{Bindings, is_bound_otherwise_by};
use super::{Brick, BrickOutput};
use crate::default_function::{role_default_function, type_default_function};
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirValueFunction, RowLayout, ValueFunctionType};
use compiler::particles::{Dimension, RuleOutput};
use compiler::pin::{InputPin, InputPinGroup};
use compiler::{CodeEnvironment, SharedModuleResolver};
use runtime::operations::prelude::DataType;
use scene_format::InlinedOutput;
use slots::prelude::EnumOption;
use slots::{
    BoundTypes, ByDimension, Carrier, DeclaredEncoding, DeclaredFunction, DeclaredInput,
    DeclaredLeaf, DeclaredParameter, DeclaredType, DeclaredValue, DeclaredValueType,
    DefaultFunction, ElementRole, Held, InputKind, InputSlot, LeafOutput, OutputFields, OutputSlot,
    OutputSlotContract, ProducedEncoding, Role, SimulationRole, SlotId, SlotType, ValueRole,
    ValueType, ValueTypeFamily, Whose, declared_input_slots,
};
use std::sync::Arc;
use utils::{Result, ResultExt, unsupported_error, user_error};

impl Brick {
    /// Its functions in the dimension `bound` binds, labelled `scene_name`, each of its inputs a
    /// parameter of the graph - edited from the default it declares, in that dimension - and each
    /// output computed by a function of the graph. Each input `bound` binds is applied to the
    /// function of that type wired into it (`HirValueFunction::apply_wired`). Built as
    /// [`InlinedOutput::FunctionOfRoleInputs`], each is the function of its role inputs, which are
    /// its arguments: no parameter of the graph, whatever `bound` binds them to. A Brick none of
    /// whose outputs a graph wires is an empty graph.
    pub fn graph(
        &self,
        scene_name: &str,
        bound: &BoundTypes,
        output: InlinedOutput,
    ) -> Result<HirGraph> {
        if let Some(reading) = &self.generic_reading
            && is_bound_otherwise_by(&reading.bindings, |name| bound.parameter(name))
        {
            let placed = (reading.bindings.keys())
                .filter_map(|name| Some((name.clone(), bound.parameter(name)?)))
                .collect();
            return (reading.parsed.brick_bound(&reading.modules, &placed)?)
                .graph(scene_name, bound, output);
        }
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
            let mut function = function_output.functions.get(dimension).clone();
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
        // Every function takes the Brick's inputs: the first one's pins type the graph's, but an
        // Enum's, which holds its option, and which each function's pin reads by number
        // (`Encoding::of_shader_value`), converted where it becomes a uniform field.
        let mut declared_parameters = Vec::new();
        for slot in parameters {
            let id = slot.contract.id.as_str();
            let slot_type = slot.contract.slot_type();
            let is_enum =
                (slot_type.as_leaf()).is_some_and(|leaf| *leaf.value_type() == ValueType::Enum);
            let pin_type = if is_enum {
                DataType::Slot(slot_type).into()
            } else {
                first.input_pin(id)?.pin_type()
            };
            let mut declared = InputPin::new_typed(id, pin_type);
            let fields = slot.fields(bound.dimension());
            declared.label = fields.label.clone();
            declared.description = fields.description.clone();
            if let Some(default) = &fields.default {
                let in_dimension = slot.contract.value_in_bound_dimension(default, bound)?;
                declared.default = Some(in_dimension.unwrap_or_else(|| default.clone()));
                declared.editing_spec = fields.editing_spec.clone();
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

/// The outputs of `declared` a graph places, their slots and the WGSL types they are declared
/// with, playing their simulation role if any: an output playing one only when it is a value
/// function of what a graph knows ([`wired_as`]).
pub(super) fn wired_outputs(
    declared: &[DeclaredOutputKind],
) -> Result<Vec<(DeclaredOutput, OutputSlot)>> {
    if declared.is_empty() {
        return Err(user_error!("the Brick declares no output").fix(
            r#"declare the one its code computes, in the json5 block: `outputs: [{id: "main", type: "Number"}]`"#,
        ));
    }
    let plain = (declared.iter())
        .filter(|output| matches!(output, DeclaredOutputKind::Plain(_)))
        .count();
    if plain > 1 {
        return Err(
            unsupported_error!("a Brick of {plain} outputs playing no simulation role")
                .fix("declare a single output"),
        );
    }
    (declared.iter())
        .filter_map(|output| match output {
            DeclaredOutputKind::Plain(declared) => Some((declared.clone(), None)),
            DeclaredOutputKind::PlayingRole(output) => {
                wired_as(output).map(|declared| (declared, Some(output.output.role)))
            }
        })
        .map(|(declared, simulation)| {
            let slot = output_slot(&declared, simulation)
                .with_context(|| format!("in the output `{}`", declared.id))
                .context("in the json5 block")?;
            Ok((declared, slot))
        })
        .collect()
}

/// What computes each of `outputs` of the Brick of code `wgsl`, its generic parameters bound as
/// `bindings` binds them, in each dimension where it `follows` the dimension, its inputs
/// `declared`.
pub(super) fn brick_outputs(
    wgsl: &Arc<str>,
    bindings: &Bindings,
    declared: &[DeclaredInput],
    outputs: Vec<(DeclaredOutput, OutputSlot)>,
    follows: bool,
    modules: &SharedModuleResolver,
) -> Result<Vec<BrickOutput>> {
    let mut values = Vec::new();
    let mut inputs = InputDeclarations {
        tables: Vec::new(),
        options: Vec::new(),
        with_bounds: (declared.iter())
            .filter(|input| input.bounds.is_some())
            .map(|input| input.id.clone())
            .collect(),
    };
    for input in declared {
        match &input.declared_type {
            DeclaredType::Table(table) => {
                (inputs.tables).push((input.id.clone(), RowLayout::of_named(&table.named()?)?));
            }
            DeclaredType::Value(_) | DeclaredType::Function(_) | DeclaredType::Generic(_) => {
                values.push(input);
                if !input.options.is_empty() {
                    (inputs.options).push((input.id.clone(), input.enum_options()?));
                }
            }
        }
    }
    let reads = ByDimension::try_build(follows, |dimension| {
        (values.iter())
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
    })
    .context("in the json5 block")?;
    (outputs.into_iter())
        .map(|(output, slot)| {
            // A Brick following no dimension computes as in 2D, wherever it is placed.
            let functions = ByDimension::try_build(follows, |dimension| {
                let environment = CodeEnvironment::new(modules.clone(), Some(dimension))
                    .with_parameters(bindings.clone());
                output_function(
                    &output,
                    wgsl,
                    reads.get(dimension),
                    &inputs,
                    dimension,
                    environment,
                )
            })?;
            Ok(BrickOutput { slot, functions })
        })
        .collect()
}

/// What a Brick's inputs declare beyond what its functions read of them.
struct InputDeclarations {
    tables: Vec<(SlotId, RowLayout)>,
    /// Each Enum input's options.
    options: Vec<(SlotId, Vec<EnumOption>)>,
    /// The inputs declaring `bounds`.
    with_bounds: Vec<SlotId>,
}

/// The function computing the output `declared` of the code `wgsl` in `dimension`, reading
/// `reads` and the Tables `inputs` declares, comparing each Enum input with its options, its
/// function inputs declaring `bounds` where they declare them, composed in `environment`.
fn output_function(
    declared: &DeclaredOutput,
    wgsl: &Arc<str>,
    reads: &[(SlotId, ValueFunctionType, InputKind)],
    inputs: &InputDeclarations,
    dimension: Dimension,
    environment: CodeEnvironment,
) -> Result<HirValueFunction> {
    let computed_type = (declared.computed_type(dimension))
        .with_context(|| format!("in the output `{}`", declared.id))
        .context("in the json5 block")?;
    let mut function = HirValueFunction::new(
        wgsl.clone(),
        declared.id.as_str(),
        computed_type,
        reads.to_vec(),
        environment,
    )
    .context("in the wgsl block")?;
    for (id, layout) in &inputs.tables {
        function.add_table(id.clone(), layout.clone())?;
    }
    for (id, options) in &inputs.options {
        function.set_options(id.as_str(), options.clone())?;
    }
    for id in &inputs.with_bounds {
        function.declare_bounds(id.as_str())?;
    }
    Ok(function)
}

/// The slot of the output `declared`, playing the simulation role `simulation` if any, following
/// the dimension when it names a ValueType without its dimension.
fn output_slot(
    declared: &DeclaredOutput,
    simulation: Option<SimulationRole>,
) -> Result<OutputSlot> {
    let leaves = ByDimension::try_build(declared.declared_type.follows_dimension(), |dimension| {
        let computed_type = declared.computed_type(dimension)?;
        Ok(LeafOutput {
            carrier: Carrier::Code,
            ..LeafOutput::new(
                computed_type.leaf_type(),
                ProducedEncoding::Fixed(Held::Value(computed_type.encoding)),
            )
        })
    })?;
    let mut contract = OutputSlotContract::of_leaves(declared.id.clone(), leaves);
    if let Some(part) = declared.role {
        contract = contract.with_role(Role::Archetype(part.part()));
    }
    if let Some(role) = simulation {
        contract = contract.with_role(Role::Simulation(role));
    }
    let label = declared.label.as_ref();
    let label_follows = label.is_some_and(ByDimension::follows_dimension);
    if label_follows && !declared.declared_type.follows_dimension() {
        return Err(user_error!(
            "the output `{}` writes its label per dimension, `2d` and `3d`, but its type is the same in both",
            declared.id
        )
        .fix("write its label once, or name its type without its dimension (`Direction`)"));
    }
    let fields = ByDimension::try_build(label_follows, |dimension| {
        Ok(OutputFields {
            label: label.map(|label| label.get(dimension).clone()),
            description: None,
        })
    })?;
    Ok(OutputSlot {
        fields,
        ..OutputSlot::new(contract)
    })
}

/// The output a graph places for `output`: a value, or a function of the position, when it reads
/// nothing else and returns one value a graph holds - a force a vector field, following the
/// dimension. `None` - no pin - for a role whose answer means nothing on a wire (a count, a
/// verdict, a birth's or a neighbour's share), and for an output reading anything but its
/// position (the velocity, the age, the rng, an attribute), for lack of a use case. A function
/// input it reads (`image(q)`) is the graph's function input as any Brick's.
// TODO(Particles) A pin for a bundle (an `init` writing several members).
pub(super) fn wired_as(output: &DeclaredRuleOutput) -> Option<DeclaredOutput> {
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
    if !means_something_on_a_wire {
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
    let returned = DeclaredLeaf {
        value_type: member.role.declared_value_type()?,
        ..DeclaredLeaf::single(member.role.value_type_in(Dimension::Two)?)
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
/// (`declared_input_slots`): each read by its code's calls, a function input's and a
/// role input's default function the one it declares, else its type's.
pub(super) fn graph_inputs(declared: &[DeclaredInput]) -> Result<Vec<InputSlot>> {
    let slots = declared_input_slots(declared).context("in the json5 block")?;
    (slots.into_iter())
        .map(|mut slot| {
            for leaf in slot.contract.leaves_mut() {
                leaf.carrier = Carrier::Code;
            }
            if slot.default_function.is_none()
                && let Some(leaf) = slot.contract.leaf_in(Dimension::Two)
            {
                let entry = if slot.contract.input_kind() == InputKind::Role {
                    role_default_function(&leaf.slot_type)?
                } else {
                    type_default_function(&leaf.slot_type)?
                };
                slot.default_function = entry.map(DefaultFunction::of_entry);
            }
            Ok(slot)
        })
        .collect()
}
