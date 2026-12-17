use crate::hir_graph::{AddressedOutputs, ErasedHirNode, ErasedOutputs, HirNode, TypedHirNode};
use crate::ir::{HirConstantDyn, HirParameterDyn, HirStoredReadDyn, IrGraph, argument_pin};
use crate::pin::{
    InputPin, InputPinGroup, InputPinView, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress,
    OutputPinSpec, OutputPins, PinType, StaticPinKind, TypedAtConstruction,
};
use crate::roles::{RoleProducers, connect_derived_role_inputs, connect_role_inputs, role_input};
use runtime::operations::prelude::{DtyImageSize, WithDataType};
use runtime::{EntryDeclaration, ValueKey};
use slots::EditingSpec;
use slots::prelude::Value;
use slots::{BoundTypes, InheritedRole, InputSlot, Role, SlotId};
use std::collections::{BTreeMap, HashMap};
use utils::{Error, OptionExt, Result, internal_error};

/// A graph of **unexpanded** HirNodes - atomic and composite mixed - that expands
/// into an `IrGraph`. The frontend's editable form: `HirGraph` is itself a HirNode
/// (`HirNode` + `TypedHirNode`), so it nests, and *what holds it* decides its
/// fate - nested in another `HirGraph` it is flattened by expansion; held as a
/// gated container's body it becomes its own compilation unit.
///
/// Its children live in their own address space (`NodeIndex` into `nodes`), so a
/// child's producers are only addresses until expansion translates them into the
/// target `IrGraph`'s real producers. See `135-Dtn Nodes and Compiler Phases.md`.
#[derive(Debug, Clone, Default, HirNode)]
pub struct HirGraph {
    #[hir_node(callees)]
    nodes: Vec<Box<dyn ErasedHirNode>>,
    /// Named input pins the parent feeds. `HirParameterDyn` nodes inside the body
    /// read them by index; a pin's `from` (set by the parent) is the external
    /// producer. A caller declares one with its default and editing spec through
    /// `forward_input`.
    pub(crate) parameters: Vec<InputPin<TypedAtConstruction>>,
    /// Its parameters playing an inherited role, one per role, declared on
    /// first use: they follow the positional ones, whatever order the two
    /// were declared in.
    role_parameters: Vec<InputPin<TypedAtConstruction>>,
    /// Which of `nodes` read which parameter: a graph nested in another reads
    /// what its parent plugged into the parameter instead.
    parameter_nodes: HashMap<NodeIndex, ParameterRef>,
    /// The read of each entry of the value store `stored_read` added, and its
    /// declaration.
    stored_reads: HashMap<ValueKey, (OutputPin<TypedAtConstruction>, EntryDeclaration)>,
    /// Why a HirNode could not be added as it was - a role pin it could not forward, a
    /// ValueFunction it reads as data it could not bake - (`add_node` returns no `Result`): the
    /// expansion reports it.
    adding_error: Option<Error>,
    /// Named outputs, each reading one child's output (in this graph's own
    /// address space).
    outputs: Vec<(String, OutputPin<TypedAtConstruction>)>,
    pub label: Option<String>,
}

/// A parameter of a `HirGraph`, by its position among its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParameterRef {
    Positional(usize),
    Role(usize),
}

/// The producer of a positional parameter, and the id of the input it is declared for.
type IdentifiedParameter = (SlotId, OutputPin<TypedAtConstruction>);

impl HirGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn nodes(&self) -> &[Box<dyn ErasedHirNode>] {
        &self.nodes
    }

    pub fn into_nodes(self) -> Vec<Box<dyn ErasedHirNode>> {
        self.nodes
    }

    pub fn outputs(&self) -> &[(String, OutputPin<TypedAtConstruction>)] {
        &self.outputs
    }

    /// Add a HirNode, returning its outputs *in this graph's address space* - the
    /// same typed handle `IrGraph::add_node` gives, rebuilt from the address the
    /// child was stored at (`AddressedOutputs`) since it stays unexpanded here.
    /// A composite's handle is unwrapped: its expansion hasn't run yet, so there
    /// is nothing to `?` on until `expand_into`.
    ///
    /// Its pins playing an inherited role, left unplugged, are forwarded: the
    /// graph's caller fills them. Plug one before adding the HirNode to override
    /// it. A ValueFunction wired into one of its pins of data is baked once expanded
    /// (`insert_bakes`), which declares the render size it bakes at on the unit.
    pub fn add_node<N>(&mut self, mut node: N) -> <N::Outputs as AddressedOutputs<N>>::Handle
    where
        N: TypedHirNode + Clone + 'static,
        N::Outputs: ErasedOutputs + AddressedOutputs<N>,
    {
        self.forward_roles(&mut node);
        let index = NodeIndex(self.nodes.len());
        let outputs = N::Outputs::at_address(index, &node);
        self.nodes.push(Box::new(node));
        outputs
    }

    /// Add a HirNode whose concrete type is not known statically - one a registry
    /// or a HirNode library handed over already boxed. The handle is the
    /// runtime-typed producer set, since there is no `Outputs` type to rebuild:
    /// the HirNode's own `output_pin_specs()` is what says how many there are and
    /// of what.
    pub fn add_erased_node(&mut self, mut node: Box<dyn ErasedHirNode>) -> OutputPins {
        self.forward_roles(node.as_mut());
        let index = NodeIndex(self.nodes.len());
        let outputs = OutputPins::of_node(index, &node);
        self.nodes.push(node);
        outputs
    }

    /// The read of the value store's entry `key`, declared as `declaration` says: one per key,
    /// every reader sharing it, since a compilation unit reads a key once - one particle scene
    /// packed twice into it reads the same values. A differing label is accepted (it is only
    /// shown); a differing type or default is an internal error.
    pub fn stored_read(
        &mut self,
        key: ValueKey,
        declaration: EntryDeclaration,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        if let Some((read, declared)) = self.stored_reads.get(&key) {
            if declared.data_type != declaration.data_type
                || declared.default != declaration.default
            {
                return Err(internal_error!(
                    "the value {key} is read twice in one graph, with different declarations"
                ));
            }
            return Ok(read.clone());
        }
        let read = self.add_node(HirStoredReadDyn::new(key.clone(), declaration.clone()));
        self.stored_reads.insert(key, (read.clone(), declaration));
        Ok(read)
    }

    /// Add a named, typed input pin, plus the `HirParameterDyn` source node that
    /// reads it from inside the body - returning that source's producer. From
    /// outside, the parent connects the pin by name like any other HirNode's.
    pub fn add_parameter<T: WithDataType + StaticPinKind + 'static>(
        &mut self,
        name: impl Into<String>,
    ) -> OutputPin<T> {
        OutputPin::new(self.add_parameter_dyn(name, T::data_type()).address)
    }

    /// [`Self::add_parameter`], at `default` - what a driver gives the entry
    /// function's when told nothing - edited as `editing_spec` says.
    pub fn add_parameter_with_default<T: WithDataType + StaticPinKind + 'static>(
        &mut self,
        name: impl Into<String>,
        default: Value,
        editing_spec: EditingSpec,
    ) -> OutputPin<T> {
        let pin = InputPin::new_typed(name, T::data_type())
            .with_default(default)
            .with_editing_spec(editing_spec);
        OutputPin::new(self.declare_parameter(pin).address)
    }

    /// [`Self::add_parameter`], of a data type known only at runtime: a
    /// Bundle input, which is one parameter per part.
    pub fn add_parameter_dyn(
        &mut self,
        name: impl Into<String>,
        pin_type: impl Into<PinType>,
    ) -> OutputPin<TypedAtConstruction> {
        self.declare_parameter(InputPin::new_typed(name, pin_type))
    }

    /// Makes `pin`, an input of a HirNode of the graph, an input of the graph itself: a parameter
    /// declared as it is, plugged into it - but a ValueFunction of a single value, which the
    /// parameter takes as that value. A pin playing an inherited role is forwarded already
    /// ([`Self::add_node`]): an internal error.
    pub fn forward_input(&mut self, pin: &mut dyn InputPinView) -> Result<()> {
        if pin.is_inherited() {
            return Err(internal_error!(
                "'{}' plays an inherited role, which its graph forwards on its own",
                pin.name()
            ));
        }
        // What a forwarded input receives is a value - a driver's, or data crossing a call - which
        // the ValueFunction input reads as a constant function of it. Only forwarding: a
        // parameter declared otherwise (`declare_parameters`) is a callee's, which code crosses
        // into as a ValueFunction (`329-Functions Across Calls.md`,
        // `345-ISF Numbers Read by Code.md`).
        let pin_type = match pin.pin_type().single_value_data() {
            Some(data_type) => data_type.into(),
            None => pin.pin_type(),
        };
        let mut declared = InputPin::new_typed(pin.name(), pin_type);
        declared.label = Some(pin.label().to_owned());
        declared.description = pin.description().map(str::to_owned);
        declared.default = pin.default_value().cloned();
        declared.editing_spec = pin.editing_spec().clone();
        declared.role = pin.role().cloned();
        declared.accepts = pin.accepts().to_vec();
        let producer = self.declare_parameter(declared);
        pin.connect(producer)
    }

    /// The next positional parameter, declared as `pin`, whose role is no
    /// inherited one (those are [`Self::role_parameter`]s), and the
    /// producer reading it.
    fn declare_parameter(
        &mut self,
        pin: InputPin<TypedAtConstruction>,
    ) -> OutputPin<TypedAtConstruction> {
        let parameter_position = self.parameters.len();
        let mut parameter = HirParameterDyn::new(parameter_position, pin.pin_type());
        parameter.role = pin.role.clone();
        parameter.name = Some(pin.name.clone());
        self.parameters.push(pin);
        let producer = self.add_node(parameter);
        self.parameter_nodes.insert(
            producer.address.node,
            ParameterRef::Positional(parameter_position),
        );
        producer
    }

    /// One parameter per input of `inputs` but those taking a scene as a function, in order, each
    /// declared as the pin a call passes it through (`argument_pin`) at a placement binding it
    /// `bound_types`: the graph of a scene of that interface, compiled for those types, which a
    /// call passes one argument per input. Returns the producers of the inputs
    /// playing no inherited role, in order, and what plays each inherited
    /// role. Errs on an input playing no inherited role after one that
    /// does: the graph's role parameters follow its positional ones.
    pub fn declare_parameters<'a>(
        &mut self,
        inputs: impl IntoIterator<Item = &'a InputSlot>,
        bound_types: &BoundTypes,
    ) -> Result<(Vec<OutputPin<TypedAtConstruction>>, RoleProducers)> {
        let (positional, roles) = self.declare_identified_parameters(inputs, bound_types)?;
        Ok((positional.into_iter().map(|(_, pin)| pin).collect(), roles))
    }

    /// [`Self::declare_parameters`], each producer of an input playing no inherited role by the
    /// id of its input.
    pub fn declare_parameters_by_id<'a>(
        &mut self,
        inputs: impl IntoIterator<Item = &'a InputSlot>,
        bound_types: &BoundTypes,
    ) -> Result<(
        BTreeMap<SlotId, OutputPin<TypedAtConstruction>>,
        RoleProducers,
    )> {
        let (positional, roles) = self.declare_identified_parameters(inputs, bound_types)?;
        Ok((positional.into_iter().collect(), roles))
    }

    fn declare_identified_parameters<'a>(
        &mut self,
        inputs: impl IntoIterator<Item = &'a InputSlot>,
        bound_types: &BoundTypes,
    ) -> Result<(Vec<IdentifiedParameter>, RoleProducers)> {
        let mut positional = Vec::new();
        let mut roles = RoleProducers::new();
        let mut after_a_role = false;
        // A scene called on each row is compiled into the graph: no parameter.
        for slot in (inputs.into_iter()).filter(|slot| !slot.contract.is_called_on_rows()) {
            let contract = &slot.contract;
            match contract.role.as_ref().and_then(Role::inherited) {
                Some(role) => {
                    roles = roles.with_parameter(role.clone(), self.role_parameter(role));
                    after_a_role = true;
                }
                None if !after_a_role => {
                    let parameter = self.declare_parameter(argument_pin(slot, bound_types)?);
                    positional.push((contract.id.clone(), parameter));
                }
                None => {
                    return Err(internal_error!(
                        "the input '{}' plays no inherited role but follows one that does",
                        contract.id
                    ));
                }
            }
        }
        Ok((positional, roles))
    }

    /// A graph giving `value`: a state's seed.
    pub fn of_constant(value: Value) -> Self {
        let mut graph = HirGraph::new();
        let constant = graph.add_node(HirConstantDyn::new(value));
        graph.set_output(constant);
        graph
    }

    /// A body of one input named `name`, whose output is what `body` makes
    /// of it: a `HirMatchOption`'s case for a value.
    pub fn of_one_parameter<T: WithDataType + StaticPinKind + 'static, P: IntoOutputPin>(
        name: impl Into<String>,
        body: impl FnOnce(&mut HirGraph, OutputPin<T>) -> P,
    ) -> Self {
        let mut graph = HirGraph::new();
        let input = graph.add_parameter::<T>(name);
        let output = body(&mut graph, input);
        graph.set_output(output);
        graph
    }

    /// The graph's render size, the parameter of that role.
    pub fn render_size(&mut self) -> OutputPin<DtyImageSize> {
        OutputPin::new(self.role_parameter(&InheritedRole::render_size()).address)
    }

    /// The producer of the graph's parameter playing `role`, declared the
    /// first time: what its caller passes for it, or for the entry function,
    /// the driver (`249-Role Parameters.md`). A role read before as another
    /// value of it is merged with it (`InheritedRole::merged_with`).
    pub fn role_parameter(&mut self, role: &InheritedRole) -> OutputPin<TypedAtConstruction> {
        let input = role_input(role);
        let position = match (self.role_parameters.iter_mut().enumerate())
            .find(|(_, parameter)| parameter.plays(role))
        {
            Some((position, parameter)) => {
                if let Some(Role::Inherited(declared)) = &mut parameter.role {
                    *declared = declared.merged_with(role);
                }
                position
            }
            None => {
                self.role_parameters.push(input.clone());
                self.role_parameters.len() - 1
            }
        };
        let parameter = ParameterRef::Role(position);
        if let Some((&node, _)) = self
            .parameter_nodes
            .iter()
            .find(|&(_, read)| *read == parameter)
        {
            let address = OutputPinAddress { node, output: 0 };
            return OutputPin::new_typed(address, input.pin_type());
        }
        // A placeholder: its index is known once every positional parameter
        // is, at expansion (`expand_children`).
        let mut node = HirParameterDyn::new(position, input.pin_type());
        node.role = input.role;
        let producer = self.add_node(node);
        self.parameter_nodes
            .insert(producer.address.node, parameter);
        producer
    }

    /// The roles of its parameters playing one, in the order a call passes
    /// them: those declared first, then each read since.
    pub fn role_parameters(&self) -> Vec<&InheritedRole> {
        self.role_parameters
            .iter()
            .filter_map(|parameter| parameter.role.as_ref().and_then(Role::inherited))
            .collect()
    }

    /// Connects each of `node`'s unplugged pins playing an inherited role to
    /// the graph's parameter of that role, declared if need be - but one
    /// derived from a role `node` is given otherwise, which is derived from
    /// that (`connect_derived_role_inputs`). A pin whose type is not its
    /// role's stays unplugged, which codegen reports.
    fn forward_roles(&mut self, node: &mut dyn InputPinGroup) {
        // TODO(Slots) a callee's `for_outputs` names its own outputs, so a
        // render size for some of them should not be the parent's: the parent
        // should declare its own render size, for the outputs it plugs them
        // into.
        let forwarded = connect_derived_role_inputs(self, node)
            .and_then(|()| connect_role_inputs(node, |role| Some(self.role_parameter(role))));
        if let Err(error) = forwarded {
            self.keep_adding_error(
                error.context("forwarding a node's role pin to the graph's parameter"),
            );
        }
    }

    /// The first error adding a HirNode met, which the expansion reports.
    fn keep_adding_error(&mut self, error: Error) {
        if self.adding_error.is_none() {
            self.adding_error = Some(error);
        }
    }

    /// Set the single (primary) output, named `"output"`.
    pub fn set_output(&mut self, output: impl IntoOutputPin) {
        self.outputs.clear();
        self.add_output("output", output);
    }

    pub fn add_output(&mut self, name: impl Into<String>, output: impl IntoOutputPin) {
        self.outputs.push((name.into(), output.into_output_pin()));
    }

    /// Expand every child into `graph`, in order, rewriting each child's input
    /// pins from this graph's address space to the target's real producers
    /// first - so a child is expanded already wired. Children push straight into
    /// the target, so there is no index-offset splice step. A child reading a
    /// parameter its parent plugged reads what the parent plugged: only the
    /// unit's own graph keeps its parameters, its role parameters after its
    /// positional ones.
    fn expand_children(
        nodes: Vec<Box<dyn ErasedHirNode>>,
        parameters: &[InputPin<TypedAtConstruction>],
        role_parameters: &[InputPin<TypedAtConstruction>],
        parameter_nodes: &HashMap<NodeIndex, ParameterRef>,
        graph: &mut IrGraph,
    ) -> Result<Vec<OutputPins>> {
        let mut expanded: Vec<OutputPins> = Vec::with_capacity(nodes.len());
        for (index, mut node) in nodes.into_iter().enumerate() {
            if let Some(&parameter) = parameter_nodes.get(&NodeIndex(index)) {
                let pin = match parameter {
                    ParameterRef::Positional(position) => parameters.get(position),
                    ParameterRef::Role(position) => role_parameters.get(position),
                }
                .with_internal_context(|| {
                    format!("node {index} reads the graph's {parameter:?}, which it has not")
                })?;
                if let Some(producer) = pin.producer() {
                    expanded.push(OutputPins::new(vec![("output".to_owned(), producer)]));
                    continue;
                }
                // TODO(Compiler) a nested graph's unplugged positional
                // parameter still reads the unit's parameter of that index,
                // the same value only by coincidence: it should be an error.
                if let ParameterRef::Role(position) = parameter {
                    let mut parameter =
                        HirParameterDyn::new(parameters.len() + position, pin.pin_type());
                    parameter.role = pin.role.clone();
                    node = Box::new(parameter);
                }
            }
            for pin in node.input_pins_mut() {
                let Some(from) = pin.from() else { continue };
                let producer = translate(
                    &expanded,
                    from,
                    &format!("node {index}'s '{}' pin", pin.name()),
                )?;
                pin.connect(producer)?;
            }
            expanded.push(node.expand_into_dyn(graph)?);
        }
        Ok(expanded)
    }

    /// Translate this graph's own named outputs into the target's producers.
    fn resolve_outputs(
        outputs: Vec<(String, OutputPin<TypedAtConstruction>)>,
        expanded: &[OutputPins],
    ) -> Result<OutputPins> {
        outputs
            .into_iter()
            .map(|(name, output)| {
                let producer =
                    translate(expanded, output.address, &format!("the '{name}' output"))?;
                Ok((name, producer))
            })
            .collect::<Result<Vec<_>>>()
            .map(OutputPins::new)
    }
}

/// This graph's address space -> the target's producers. `reader` names who is
/// reading, for the error. A HirNode addressed past what has been expanded is a
/// forward reference: a child may only read one added before it.
fn translate(
    expanded: &[OutputPins],
    address: OutputPinAddress,
    reader: &str,
) -> Result<OutputPin<TypedAtConstruction>> {
    expanded
        .get(address.node.0).with_internal_context(|| format!("{reader} reads node {}, which is not (yet) in this graph - a node may only read one added before it",
    address.node.0))?
        .at(address.output)
}

impl HirGraph {
    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.outputs
            .iter()
            .map(|(name, output)| OutputPinSpec::new(name.clone(), output.pin_type()))
            .collect()
    }
}

impl TypedHirNode for HirGraph {
    type Outputs = Result<OutputPins>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let Self {
            nodes,
            outputs,
            parameters,
            role_parameters,
            parameter_nodes,
            adding_error,
            ..
        } = self;
        if let Some(error) = adding_error {
            return Err(error);
        }
        let expanded = Self::expand_children(
            nodes,
            &parameters,
            &role_parameters,
            &parameter_nodes,
            graph,
        )?;
        Self::resolve_outputs(outputs, &expanded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::flat_color_image;
    use crate::ir::{HirConstant, HirFlatColorImage};
    use crate::test_utils::{codegen_blocking, compile_blocking};
    use runtime::operations::prelude::{DataType, DtyNumber};
    use slots::Role;
    use slots::prelude::ColorValue;

    /// Two children wired to each other flatten into one `IrGraph`, and the
    /// graph's named output resolves to the right expanded producer.
    #[test]
    fn expands_its_children_into_the_target_graph() {
        let mut hir_graph = HirGraph::new();
        let color = hir_graph.add_node(HirConstant::new(ColorValue::new(1., 0., 1., 1.)));
        let size = hir_graph.render_size();
        let flat_color = {
            let mut flat_color = HirFlatColorImage::new();
            flat_color.color.connect(color);
            flat_color.size.connect(size);
            hir_graph.add_node(flat_color)
        };
        hir_graph.set_output(flat_color);

        let mut graph = IrGraph::new();
        let outputs = graph.add_node(hir_graph).unwrap();
        graph.set_output(outputs.output_pin().unwrap());

        assert_eq!(
            graph.nodes.len(),
            3,
            "the children land in the target graph"
        );
        assert!(codegen_blocking(&graph).is_ok());
    }

    /// A ValueFunction wired into an input requiring stored data is baked there: a shape drawn
    /// where a colour image is read, a colour as it is. Unbaked, the function would reach the
    /// codegen, which refuses it (`verify_value_functions_stay_in_their_unit`).
    #[test]
    fn a_function_read_as_an_image_is_baked_into_one() {
        use crate::image::HirAddedImages;
        use crate::test_utils::image_function as function;
        use slots::{AlphaEncoding, Encoding};
        let mut graph = HirGraph::new();
        let disk = graph.add_node(function(
            "fn main(position: vec2f) -> f32 { return length(position) - 0.5; }",
            Encoding::SignedDistance,
        ));
        let red = graph.add_node(function(
            "fn main(position: vec2f) -> vec4f { return vec4f(1.0, 0.0, 0.0, 1.0); }",
            Encoding::linear_color(AlphaEncoding::Premultiplied),
        ));
        let added = {
            let mut added = HirAddedImages::new();
            added.a.connect(disk).unwrap();
            added.b.connect(red).unwrap();
            graph.add_node(added)
        };
        graph.set_output(added);
        let compiled = crate::test_utils::compile_root_blocking(Box::new(graph));
        assert!(compiled.is_ok(), "{:?}", compiled.err());
    }

    /// A function of a number wired where an image of colours is read is baked as a grey, the
    /// colour a number reads as; a function of a ValueType no colour reads, a length, is refused
    /// where it is wired, as a stored image of lengths would be.
    #[test]
    fn a_function_into_an_image_of_colours_is_baked_only_if_it_reads_as_one() {
        use crate::ir::ValueFunctionType;
        use crate::pin::baked_value_type;
        use slots::{Encoding, Form, ValueType};
        let function_of = |encoding: Encoding| ValueFunctionType {
            encoding: encoding.into(),
            form: Form::FUNCTION_OF_A_POSITION_2D,
        };
        let connect = |function: &ValueFunctionType| {
            let mut colors = InputPin::new_typed("colors", DataType::COLOR_IMAGE);
            let producer =
                OutputPin::new_typed(OutputPinAddress::new(NodeIndex(0)), function.pin_type());
            colors.connect(producer)
        };

        let numbers = function_of(Encoding::Number);
        assert!(connect(&numbers).is_ok());
        assert_eq!(
            baked_value_type(&numbers, &DataType::COLOR_IMAGE),
            Some(ValueType::Color)
        );

        assert!(connect(&function_of(Encoding::Length)).is_err());
    }

    /// A role parameter follows the positional ones even when declared
    /// first: a container passes its positional arguments at the front.
    #[test]
    fn a_role_parameter_follows_the_positional_ones_whatever_the_order() {
        let mut graph = HirGraph::new();
        let size = graph.render_size();
        let _ = graph.add_parameter::<DtyNumber>("amount");
        let image = flat_color_image(&mut graph, size, ColorValue::TRANSPARENT);
        graph.set_output(image);
        let names: Vec<&str> = graph.input_pins().iter().map(|pin| pin.name()).collect();
        assert_eq!(names, ["amount", "render_size"]);

        let executable = compile_blocking(Box::new(graph)).unwrap();
        let read = executable
            .entry_function()
            .code
            .parameters
            .iter()
            .find(|(_, parameter)| parameter.role.as_ref().is_some_and(Role::is_inherited))
            .map(|(index, _)| *index);
        assert_eq!(read, Some(1));
    }

    /// A scene's graph takes its interface's inputs in order, its role
    /// parameters after the others: an interface putting an input playing
    /// no inherited role after one that does would shift what a call passes.
    #[test]
    fn declared_parameters_follow_the_interface_order() {
        use slots::{AcceptedEncodings, Encoding, InputSlotContract, LeafType, SlotId, ValueType};
        let number = InputSlot::new(InputSlotContract::new(
            SlotId::new("amount").unwrap(),
            LeafType::single(ValueType::Number),
            AcceptedEncodings::only(Encoding::Number),
        ));
        let render_size = InputSlot::of_inherited_role(InheritedRole::render_size());

        let mut graph = HirGraph::new();
        let (positional, roles) = graph
            .declare_parameters(
                &[number.clone(), render_size.clone()],
                &BoundTypes::default(),
            )
            .unwrap();
        assert_eq!(positional.len(), 1);
        assert!(roles.producer_of(&InheritedRole::render_size()).is_some());
        let names: Vec<&str> = graph.input_pins().iter().map(|pin| pin.name()).collect();
        assert_eq!(names, ["amount", "render_size"]);

        assert!(
            HirGraph::new()
                .declare_parameters(&[render_size, number], &BoundTypes::default())
                .is_err()
        );
    }

    /// A nested `HirGraph` is flattened too - nesting is not a compilation
    /// boundary, only a gated container is.
    #[test]
    fn a_nested_hir_graph_is_flattened() {
        let mut inner = HirGraph::new();
        let size = inner.render_size();
        inner.set_output(size);

        let mut outer = HirGraph::new();
        // A nested graph's output set is only known at build time, so its handle
        // is an `OutputPins` - unlike an atomic's single typed pin.
        let inner_size = outer.add_node(inner).output_pin().unwrap();
        let flat_color = {
            let mut flat_color = HirFlatColorImage::new();
            flat_color
                .color
                .connect(outer.add_node(HirConstant::new(ColorValue::new(0., 1., 0., 1.))));
            flat_color.size.connect(inner_size).unwrap();
            outer.add_node(flat_color)
        };
        outer.set_output(flat_color);

        let mut graph = IrGraph::new();
        let outputs = graph.add_node(outer).unwrap();
        graph.set_output(outputs.output_pin().unwrap());
        assert_eq!(
            graph.nodes.len(),
            3,
            "no nesting survives expansion, and the inner graph reads the outer one's render size"
        );
        assert!(codegen_blocking(&graph).is_ok());
    }

    #[test]
    fn pins_nested_in_vec_elements_enumerate() {
        use runtime::operations::prelude::DtyAnyImage;
        use slots::AcceptedEncodings;

        #[derive(Debug, Clone)]
        struct Slot {
            _group: u32,
            pin: InputPin<DtyAnyImage>,
        }
        #[derive(Debug, Clone, HirNode)]
        struct HirNestedPins {
            #[hir_node(pin_in = "pin")]
            slots: Vec<Slot>,
        }
        impl HirNestedPins {
            fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
                Vec::new()
            }
        }

        let mut node = HirNestedPins {
            slots: vec![
                Slot {
                    _group: 0,
                    pin: InputPin::new_accepting("first", AcceptedEncodings::Any),
                },
                Slot {
                    _group: 2,
                    pin: InputPin::new_accepting("second", AcceptedEncodings::Any),
                },
            ],
        };
        let names: Vec<&str> = node.input_pins().iter().map(|pin| pin.name()).collect();
        assert_eq!(names, ["first", "second"]);
        assert_eq!(node.input_pins_mut().len(), 2);
    }
}
