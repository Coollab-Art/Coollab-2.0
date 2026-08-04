use crate::ir::{
    AnyDataNode, DataNode, DtnGraphInput, InputPin, InputPinView, IrGraph, NodeIndex, NodeOutputs,
    OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction, TypedDataNode,
};
use runtime::operations::prelude::WithDataType;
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
#[derive(Debug, Clone, Default)]
pub struct DataGraph {
    nodes: Vec<Box<dyn AnyDataNode>>,
    /// Named boundary inputs the parent feeds. `DtnGraphInput` nodes inside the
    /// body read them by index; a port's `from` (set by the parent) is the
    /// external producer.
    pub inputs: Vec<InputPin<TypedAtConstruction>>,
    /// Named outputs, each reading one child's output (in this graph's own
    /// address space).
    outputs: Vec<(String, OutputPin<TypedAtConstruction>)>,
    pub label: Option<String>,
}

impl DataGraph {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a node, returning its outputs *in this graph's address space*. Unlike
    /// `IrGraph::add_node` this is type-erased - a heterogeneous child list
    /// cannot keep each child's `Outputs` type - so a single-output child's
    /// producer is recovered with `.sole()`.
    pub fn add_node(&mut self, node: impl AnyDataNode + 'static) -> NodeOutputs {
        let index = NodeIndex(self.nodes.len());
        let outputs = NodeOutputs::of_node(index, &node);
        self.nodes.push(Box::new(node));
        outputs
    }

    /// Register a named, typed boundary input and add the `DtnGraphInput` source
    /// node that reads it, returning its producer for use inside the body.
    pub fn add_boundary_input<T: WithDataType + StaticPinKind + 'static>(
        &mut self,
        name: impl Into<String>,
    ) -> Result<OutputPin<TypedAtConstruction>> {
        let slot = self.inputs.len();
        self.inputs.push(InputPin::new_typed(name, T::DATA_TYPE));
        self.add_node(DtnGraphInput::<T>::new(slot)).sole()
    }

    /// Set the single (primary) output, named `"output"`.
    pub fn set_output(&mut self, output: OutputPin<TypedAtConstruction>) {
        self.outputs.clear();
        self.add_output("output", output);
    }

    pub fn add_output(&mut self, name: impl Into<String>, output: OutputPin<TypedAtConstruction>) {
        self.outputs.push((name.into(), output));
    }

    /// Expand every child into `graph`, in order, rewriting each child's input
    /// pins from this graph's address space to the target's real producers
    /// first - so a child is expanded already wired. Children push straight into
    /// the target, so there is no index-offset splice step.
    fn expand_children(self, graph: &mut IrGraph) -> Result<Vec<NodeOutputs>> {
        let mut expanded: Vec<NodeOutputs> = Vec::with_capacity(self.nodes.len());
        for (index, mut node) in self.nodes.into_iter().enumerate() {
            for pin in node.input_pins_mut() {
                let Some(from) = pin.from() else { continue };
                // A child may only read a child added before it.
                let Some(producer) = expanded
                    .get(from.node.0)
                    .map(|outputs: &NodeOutputs| outputs.at(from.output))
                    .transpose()?
                else {
                    return Err(format!(
                        "node {index}'s '{}' pin reads node {} , which is not (yet) in this graph - a node may only read one added before it",
                        pin.name(),
                        from.node.0
                    )
                    .into());
                };
                pin.connect(producer)?;
            }
            expanded.push(node.expand_into_dyn(graph)?);
        }
        Ok(expanded)
    }

    /// Translate this graph's own named outputs into the target's producers.
    fn resolve_outputs(
        outputs: Vec<(String, OutputPin<TypedAtConstruction>)>,
        expanded: &[NodeOutputs],
    ) -> Result<NodeOutputs> {
        outputs
            .into_iter()
            .map(|(name, output)| {
                let address = output.address;
                let producer = expanded
                    .get(address.node.0)
                    .ok_or_else(|| {
                        format!("the '{name}' output reads a node that is not in this graph")
                    })?
                    .at(address.output)?;
                Ok((name, producer))
            })
            .collect::<Result<Vec<_>>>()
            .map(NodeOutputs::new)
    }
}

impl DataNode for DataGraph {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.inputs.iter().map(|pin| pin as &dyn InputPinView).collect()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.inputs
            .iter_mut()
            .map(|pin| pin as &mut dyn InputPinView)
            .collect()
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        self.outputs
            .iter()
            .map(|(name, output)| OutputPinSpec::new(name.clone(), output.data_type()))
            .collect()
    }
}

impl TypedDataNode for DataGraph {
    type Outputs = Result<NodeOutputs>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let outputs = self.outputs.clone();
        let expanded = self.expand_children(graph)?;
        Self::resolve_outputs(outputs, &expanded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DtnConstant, DtnFlatColor, DtnRenderSize, codegen};
    use values::prelude::ColorValue;

    /// Two children wired to each other flatten into one `IrGraph`, and the
    /// graph's named output resolves to the right expanded producer.
    #[test]
    fn expands_its_children_into_the_target_graph() {
        let mut data_graph = DataGraph::new();
        let color = data_graph
            .add_node(DtnConstant::new(ColorValue::new(1., 0., 1., 1.)))
            .sole()
            .unwrap();
        let size = data_graph.add_node(DtnRenderSize).sole().unwrap();
        let flat_color = {
            let mut flat_color = DtnFlatColor::new();
            flat_color.color.connect(color).unwrap();
            flat_color.size.connect(size).unwrap();
            data_graph.add_node(flat_color)
        };
        data_graph.set_output(flat_color.sole().unwrap());

        let mut graph = IrGraph::new();
        let outputs = graph.add_node(data_graph).unwrap();
        graph.set_output(outputs.sole().unwrap());

        assert_eq!(graph.nodes.len(), 3, "the children land in the target graph");
        assert!(codegen(&graph).is_ok());
    }

    /// A nested `DataGraph` is flattened too - nesting is not a compilation
    /// boundary, only a gated container is.
    #[test]
    fn a_nested_data_graph_is_flattened() {
        let mut inner = DataGraph::new();
        let size = inner.add_node(DtnRenderSize).sole().unwrap();
        inner.set_output(size);

        let mut outer = DataGraph::new();
        let inner_size = outer.add_node(inner).sole().unwrap();
        let flat_color = {
            let mut flat_color = DtnFlatColor::new();
            flat_color
                .color
                .connect(
                    outer
                        .add_node(DtnConstant::new(ColorValue::new(0., 1., 0., 1.)))
                        .sole()
                        .unwrap(),
                )
                .unwrap();
            flat_color.size.connect(inner_size).unwrap();
            outer.add_node(flat_color)
        };
        outer.set_output(flat_color.sole().unwrap());

        let mut graph = IrGraph::new();
        let outputs = graph.add_node(outer).unwrap();
        graph.set_output(outputs.sole().unwrap());
        assert_eq!(graph.nodes.len(), 3, "no nesting survives expansion");
        assert!(codegen(&graph).is_ok());
    }
}
