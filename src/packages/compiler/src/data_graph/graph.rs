use crate::callee::role_input;
use crate::data_graph::{AddressedOutputs, DataNode, ErasedDataNode, ErasedOutputs, TypedDataNode};
use crate::ir::{DtnParameter, DtnParameterDyn, IrGraph};
use crate::pin::{
    InputPin, IntoOutputPin, NodeIndex, OutputPin, OutputPinAddress, OutputPinSpec, OutputPins,
    StaticPinKind, TypedAtConstruction,
};
use runtime::operations::prelude::{DataType, DtyImageSize, WithDataType};
use slots::Role;
use utils::OptionExt;
use utils::Result;

/// A graph of **unexpanded** nodes - atomic and composite mixed - that expands
/// into an `IrGraph`. The frontend's editable form: `DataGraph` is itself a node
/// (`DataNode` + `TypedDataNode`), so it nests, and *what holds it* decides its
/// fate - nested in another `DataGraph` it is flattened by expansion; held as a
/// gated container's body it becomes its own compilation unit.
///
/// Its children live in their own address space (`NodeIndex` into `nodes`), so a
/// child's producers are only addresses until expansion translates them into the
/// target `IrGraph`'s real producers. See `135-Dtn Nodes and Compiler Phases.md`.
#[derive(Debug, Clone, Default, DataNode)]
pub struct DataGraph {
    nodes: Vec<Box<dyn ErasedDataNode>>,
    /// Named input pins the parent feeds. `DtnParameter` nodes inside the body
    /// read them by index; a pin's `from` (set by the parent) is the external
    /// producer.
    // TODO(Compiler) should be `pub(crate)` like every other pin `Vec`, but a
    // graph's input pins are a caller-authored *parameter signature* (the composer
    // owns the names and metadata), and a `plug_inputs.rs` test extends this
    // directly to build metadata-carrying pins. Needs a method that covers that first.
    pub parameters: Vec<InputPin<TypedAtConstruction>>,
    /// Which of `nodes` read which parameter: a graph nested in another reads
    /// what its parent plugged into the parameter instead.
    parameter_reads: Vec<(NodeIndex, usize)>,
    /// Named outputs, each reading one child's output (in this graph's own
    /// address space).
    outputs: Vec<(String, OutputPin<TypedAtConstruction>)>,
    pub label: Option<String>,
}

impl DataGraph {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn nodes(&self) -> &[Box<dyn ErasedDataNode>] {
        &self.nodes
    }

    pub fn into_nodes(self) -> Vec<Box<dyn ErasedDataNode>> {
        self.nodes
    }

    pub fn outputs(&self) -> &[(String, OutputPin<TypedAtConstruction>)] {
        &self.outputs
    }

    /// Add a node, returning its outputs *in this graph's address space* - the
    /// same typed handle `IrGraph::add_node` gives, rebuilt from the address the
    /// child was stored at (`AddressedOutputs`) since it stays unexpanded here.
    /// A composite's handle is unwrapped: its expansion hasn't run yet, so there
    /// is nothing to `?` on until `expand_into`.
    ///
    /// Its pins playing an inherited role, left unplugged, are forwarded: the
    /// graph's caller fills them (`Self::role_parameter`). Plug one before
    /// adding the node to override it.
    pub fn add_node<N>(&mut self, mut node: N) -> <N::Outputs as AddressedOutputs<N>>::Handle
    where
        N: TypedDataNode + Clone + 'static,
        N::Outputs: ErasedOutputs + AddressedOutputs<N>,
    {
        self.forward_roles(&mut node);
        let index = NodeIndex(self.nodes.len());
        let outputs = N::Outputs::at_address(index, &node);
        self.nodes.push(Box::new(node));
        outputs
    }

    /// Add a node whose concrete type is not known statically - one a registry
    /// or a node library handed over already boxed. The handle is the
    /// runtime-typed producer set, since there is no `Outputs` type to rebuild:
    /// the node's own `output_pin_specs()` is what says how many there are and
    /// of what.
    pub fn add_erased_node(&mut self, mut node: Box<dyn ErasedDataNode>) -> OutputPins {
        self.forward_roles(node.as_mut());
        let index = NodeIndex(self.nodes.len());
        let outputs = OutputPins::of_node(index, &node);
        self.nodes.push(node);
        outputs
    }

    /// Add a named, typed input pin, plus the `DtnParameter` source node that
    /// reads it from inside the body - returning that source's producer. From
    /// outside, the parent connects the pin by name like any other node's.
    pub fn add_parameter<T: WithDataType + StaticPinKind + 'static>(
        &mut self,
        name: impl Into<String>,
    ) -> OutputPin<T> {
        let index = self.parameters.len();
        self.parameters
            .push(InputPin::new_typed(name, T::data_type()));
        self.parameter_reads
            .push((NodeIndex(self.nodes.len()), index));
        self.add_node(DtnParameter::<T>::new(index))
    }

    /// A body of one input named `name`, whose output is what `body` makes
    /// of it: a `DtnMatchOption`'s case for a value.
    pub fn of_one_parameter<T: WithDataType + StaticPinKind + 'static, P: IntoOutputPin>(
        name: impl Into<String>,
        body: impl FnOnce(&mut DataGraph, OutputPin<T>) -> P,
    ) -> Self {
        let mut graph = DataGraph::new();
        let input = graph.add_parameter::<T>(name);
        let output = body(&mut graph, input);
        graph.set_output(output);
        graph
    }

    /// The producer of the graph's parameter playing `role`, declared at the
    /// next index the first time: what its caller passes for it, or for the
    /// entry function, the driver (`248-Scenes Declare Slots.md`). Errors for
    /// a local role, which no caller passes on its own.
    pub fn role_parameter(&mut self, role: Role) -> Result<OutputPin<TypedAtConstruction>> {
        let input = role_input(&role).with_internal_context(|| {
            format!("the {role:?} role is a node's own, which no caller passes")
        })?;
        Ok(self.parameter_playing(input))
    }

    /// The graph's render size: `role_parameter` of a role that is always
    /// inherited.
    pub fn render_size(&mut self) -> OutputPin<DtyImageSize> {
        let input =
            InputPin::new_typed("render_size", DataType::IMAGE_SIZE).with_role(Role::RenderSize {
                for_outputs: Vec::new(),
            });
        OutputPin::new(self.parameter_playing(input).address)
    }

    /// The producer of the graph's parameter playing `input`'s role, `input`
    /// declared the first time.
    fn parameter_playing(
        &mut self,
        input: InputPin<TypedAtConstruction>,
    ) -> OutputPin<TypedAtConstruction> {
        let index = match self
            .parameters
            .iter()
            .position(|parameter| parameter.role == input.role)
        {
            Some(index) => index,
            None => {
                self.parameters.push(input.clone());
                self.parameters.len() - 1
            }
        };
        let mut parameter = DtnParameterDyn::new(index, input.data_type());
        parameter.role = input.role;
        self.parameter_reads
            .push((NodeIndex(self.nodes.len()), index));
        self.add_node(parameter)
    }

    /// Connects each of `node`'s unplugged pins playing an inherited role to
    /// the graph's parameter of that role, declared if need be. A pin whose
    /// type is not its role's stays unplugged, which codegen reports.
    fn forward_roles(&mut self, node: &mut dyn DataNode) {
        for pin in node.input_pins_mut() {
            if pin.from().is_some() {
                continue;
            }
            if let Some(input) = pin.role().and_then(role_input) {
                let producer = self.parameter_playing(input);
                // A mismatch leaves it unplugged, which codegen reports.
                let _ = pin.connect(producer);
            }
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
    /// unit's own graph keeps its parameters.
    fn expand_children(
        nodes: Vec<Box<dyn ErasedDataNode>>,
        parameters: &[InputPin<TypedAtConstruction>],
        parameter_reads: &[(NodeIndex, usize)],
        graph: &mut IrGraph,
    ) -> Result<Vec<OutputPins>> {
        let mut expanded: Vec<OutputPins> = Vec::with_capacity(nodes.len());
        for (index, mut node) in nodes.into_iter().enumerate() {
            let plugged = parameter_reads
                .iter()
                .find(|(node, _)| node.0 == index)
                .and_then(|&(_, parameter)| parameters.get(parameter)?.producer());
            if let Some(producer) = plugged {
                expanded.push(OutputPins::new(vec![("output".to_owned(), producer)]));
                continue;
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
/// reading, for the error. A node addressed past what has been expanded is a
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

impl DataGraph {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.outputs
            .iter()
            .map(|(name, output)| OutputPinSpec::new(name.clone(), output.data_type()))
            .collect()
    }
}

impl TypedDataNode for DataGraph {
    type Outputs = Result<OutputPins>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let Self {
            nodes,
            outputs,
            parameters,
            parameter_reads,
            ..
        } = self;
        let expanded = Self::expand_children(nodes, &parameters, &parameter_reads, graph)?;
        Self::resolve_outputs(outputs, &expanded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DtnConstant, DtnFlatColorImage};
    use crate::test_utils::codegen_blocking;
    use slots::prelude::ColorValue;

    /// Two children wired to each other flatten into one `IrGraph`, and the
    /// graph's named output resolves to the right expanded producer.
    #[test]
    fn expands_its_children_into_the_target_graph() {
        let mut data_graph = DataGraph::new();
        let color = data_graph.add_node(DtnConstant::new(ColorValue::new(1., 0., 1., 1.)));
        let size = data_graph.render_size();
        let flat_color = {
            let mut flat_color = DtnFlatColorImage::new();
            flat_color.color.connect(color);
            flat_color.size.connect(size);
            data_graph.add_node(flat_color)
        };
        data_graph.set_output(flat_color);

        let mut graph = IrGraph::new();
        let outputs = graph.add_node(data_graph).unwrap();
        graph.set_output(outputs.output_pin().unwrap());

        assert_eq!(
            graph.nodes.len(),
            3,
            "the children land in the target graph"
        );
        assert!(codegen_blocking(&graph).is_ok());
    }

    /// A nested `DataGraph` is flattened too - nesting is not a compilation
    /// boundary, only a gated container is.
    #[test]
    fn a_nested_data_graph_is_flattened() {
        let mut inner = DataGraph::new();
        let size = inner.render_size();
        inner.set_output(size);

        let mut outer = DataGraph::new();
        // A nested graph's output set is only known at build time, so its handle
        // is an `OutputPins` - unlike an atomic's single typed pin.
        let inner_size = outer.add_node(inner).output_pin().unwrap();
        let flat_color = {
            let mut flat_color = DtnFlatColorImage::new();
            flat_color
                .color
                .connect(outer.add_node(DtnConstant::new(ColorValue::new(0., 1., 0., 1.))));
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
        use runtime::operations::prelude::DtyImage;

        #[derive(Debug, Clone)]
        struct Slot {
            _group: u32,
            pin: InputPin<DtyImage>,
        }
        #[derive(Debug, Clone, DataNode)]
        struct DtnNestedPins {
            #[data_node(pin_in = "pin")]
            slots: Vec<Slot>,
        }
        impl DtnNestedPins {
            fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
                Vec::new()
            }
        }

        let mut node = DtnNestedPins {
            slots: vec![
                Slot {
                    _group: 0,
                    pin: InputPin::new("first"),
                },
                Slot {
                    _group: 2,
                    pin: InputPin::new("second"),
                },
            ],
        };
        let names: Vec<&str> = node.input_pins().iter().map(|pin| pin.name()).collect();
        assert_eq!(names, ["first", "second"]);
        assert_eq!(node.input_pins_mut().len(), 2);
    }
}
