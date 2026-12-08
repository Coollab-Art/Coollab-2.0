use super::declaration::{DeclaredOutput, DeclaredOutputKind, DeclaredRuleOutput};
use super::generics::{Bindings, is_bound_otherwise_by};
use super::{Brick, BrickOutput};
use crate::default_function::role_default_function;
use compiler::hir_graph::HirGraph;
use compiler::ir::{HirValueFunction, RowLayout, ValueFunctionType};
use compiler::particles::{Dimension, RuleOutput};
use compiler::pin::InputPinGroup;
use compiler::{CodeEnvironment, OutputsAs, SharedModuleResolver};
use slots::prelude::EnumOption;
use slots::{
    BoundTypes, Bounds, ByDimension, Carrier, DeclaredEncoding, DeclaredFunction, DeclaredInput,
    DeclaredLeaf, DeclaredParameter, DeclaredType, DeclaredValue, DeclaredValueType,
    DefaultFunction, ElementRole, Form, InputKind, InputSlot, LeafOutput, LeafType, OutputFields,
    OutputSlot, OutputSlotContract, Role, SimulationRole, SlotId, SlotType, ValueRole,
    ValueTypeFamily, Whose, Widget, declared_input_slots,
};
use std::sync::Arc;
use utils::{Result, ResultExt, unsupported_error, user_error};

impl Brick {
    /// Its functions in the dimension `bound` binds, labelled `scene_name`, each of its inputs a
    /// parameter of the graph - edited from the default it declares, in that dimension - and each
    /// output computed by a function of the graph. Each input `bound` binds is applied to the
    /// function of that type wired into it (`HirValueFunction::apply_wired`). Built as
    /// [`OutputsAs::FunctionOf`] some of its inputs, each is the function of them, its arguments:
    /// no parameter of the graph, whatever `bound` binds them to; its other inputs stay parameters,
    /// captured by what reads the function. A Brick none of whose outputs a graph wires is an
    /// empty graph.
    pub fn graph(
        &self,
        scene_name: &str,
        bound: &BoundTypes,
        output: &OutputsAs,
    ) -> Result<HirGraph> {
        if let Some(reading) = &self.generic_reading
            && is_bound_otherwise_by(&reading.bindings, |name| bound.parameter_encoding(name))
        {
            let placed = (reading.bindings.keys())
                .filter_map(|name| Some((name.clone(), bound.parameter_encoding(name)?)))
                .collect();
            return (reading.parsed.brick_bound(&reading.modules, &placed)?)
                .graph(scene_name, bound, output);
        }
        let mut graph = HirGraph::new();
        let parameters: Vec<&InputSlot> = (self.inputs.iter())
            .filter(|slot| !output.is_argument(&slot.contract.id))
            .collect();
        let dimension = bound.dimension();
        let mut functions = Vec::new();
        for function_output in &self.outputs {
            let mut function = function_output.functions.get(dimension).clone();
            function.label = Some(scene_name.to_owned());
            for slot in &parameters {
                let id = &slot.contract.id;
                if let Some(SlotType::Leaf(wired)) = bound.type_of(id) {
                    (function.apply_wired(id.as_str(), wired, bound.applied_encoding(id)))
                        .with_context(|| format!("applying what is wired into `{id}`"))?;
                }
            }
            if !output.arguments().is_empty() {
                function = function.as_function_of(output.arguments())?;
            }
            functions.push((function_output.slot.contract.id.as_str(), function));
        }
        if functions.is_empty() {
            return Ok(graph);
        }
        // Every function takes the Brick's inputs, each a parameter of the graph typed as a call
        // passes it, which a function's pin reads as it is: an Enum's option as data, which its
        // pin reads by number (`Encoding::of_shader_value`), converted where it becomes a uniform
        // field.
        let (producers, _) = graph.declare_parameters(parameters.iter().copied(), bound)?;
        for (slot, producer) in parameters.iter().zip(producers) {
            for (_, function) in &mut functions {
                (function.input_pin(slot.contract.id.as_str())?).connect(producer.clone())?;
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
        spaces: (declared.iter())
            .filter_map(|input| Some((input.id.clone(), input.encoding.space_input()?.clone())))
            .collect(),
        with_bounds: (declared.iter())
            .filter_map(|input| Some((input.id.clone(), input.bounds.clone()?)))
            .collect(),
    };
    for input in declared {
        match &input.declared_type {
            DeclaredType::Table(table) => {
                let layout = RowLayout::of_named(&table.named()?, &input.encoding)
                    .with_context(|| format!("in input `{}`", input.id))
                    .context("in the json5 block")?;
                (inputs.tables).push((input.id.clone(), layout));
            }
            DeclaredType::Value(_) | DeclaredType::Function(_) | DeclaredType::Generic(_) => {
                values.push(input);
                let options = input.enum_options()?;
                if !options.is_empty() {
                    (inputs.options).push((input.id.clone(), options));
                }
            }
        }
    }
    let reads = ByDimension::try_build(follows, |dimension| {
        (values.iter())
            .map(|input| {
                let in_input = || format!("in input `{}`", input.id);
                let encoding = (input.code_encoding(dimension)).with_context(in_input)?;
                let form = (input.slot_type(dimension))
                    .with_context(in_input)?
                    .form()
                    .clone();
                let kind = if input.plays_a_part() {
                    InputKind::Role
                } else {
                    InputKind::Ordinary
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
    /// The inputs declaring `bounds`, and what they declare.
    with_bounds: Vec<(SlotId, Bounds)>,
    /// Each input reading a colour in a space known only at runtime, and the input naming it.
    spaces: Vec<(SlotId, SlotId)>,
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
    let computed_space = declared.encoding.space_input();
    let environment = environment.computing(computed_type.encoding, computed_space);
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
    for (id, bounds) in &inputs.with_bounds {
        function.declare_bounds(id.as_str(), bounds.clone())?;
    }
    for (id, space) in &inputs.spaces {
        function.read_in_space_of(id.as_str(), space)?;
    }
    if let Some(space) = computed_space {
        function.compute_in_space_of(space)?;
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
        Ok(LeafOutput::computed_by_code(
            computed_type.leaf_type(),
            computed_type.encoding,
        ))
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
        return Some((DeclaredType::Value(returned), member.encoding.clone()));
    }
    let function = DeclaredFunction {
        parameters,
        returns: DeclaredValue {
            declared_leaf: returned,
            encoding: member.encoding.clone(),
        },
    };
    Some((
        DeclaredType::Function(function),
        DeclaredEncoding::default(),
    ))
}

/// The inputs `declared` as a graph reads them, following the dimension
/// (`declared_input_slots`): each read by its code's calls, a picker's default function the one it
/// declares, else its type's ([`role_default_function`]); a value widget's none. A user error on a
/// picker of a single value declaring no function where none stands in for its type.
pub(super) fn graph_inputs(declared: &[DeclaredInput]) -> Result<Vec<InputSlot>> {
    let has_stand_in = |leaf: &LeafType| matches!(role_default_function(leaf), Ok(Some(_)));
    let slots = declared_input_slots(declared, Carrier::Code, &has_stand_in)
        .context("in the json5 block")?;
    (slots.into_iter().zip(declared))
        .map(|(mut slot, declared)| {
            let is_picker = declared.widget(&has_stand_in)? == Widget::Function;
            if is_picker
                && slot.default_function.is_none()
                && let Some(leaf) = slot.contract.leaf_in(Dimension::Two)
            {
                let entry = role_default_function(&leaf.slot_type)?;
                if entry.is_none() && *leaf.slot_type.form() == Form::Value {
                    return Err(user_error!(
                        "its input '{}' is a picker, but no function stands in for a {}",
                        declared.id,
                        leaf.slot_type.value_type().label()
                    )
                    .fix("write the function it places as its `default`"));
                }
                slot.default_function = entry.map(DefaultFunction::of_entry);
            }
            Ok(slot)
        })
        .collect()
}
