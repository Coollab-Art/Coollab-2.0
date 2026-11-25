use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{ConnectInto, InputPin, OutputPinSpec, OutputPins, connected_pin};
use runtime::operations::prelude::*;
use slots::{Encoding, IntWidth, MemberPath, Produces};

/// `values` sorted by its key words on the GPU, stably (`OpSortByKeys`):
/// the most significant word added first, so (cell, element id) sorts by
/// cell, then by element id. An output per key word, `key_N`, each sorted,
/// then `values`, as many as `values` counts.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpSortByKeys)]
pub struct DtnSortByKeys {
    pub label: Option<String>,
    pub(crate) keys: Vec<InputPin<DtyBuffer<DtyInteger>>>,
    pub values: InputPin<DtyBuffer<DtyInteger>>,
}

impl DtnSortByKeys {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sorts by `key` too, after the key words added before (pin named
    /// `key_N`, N its position).
    pub fn add_key_word<P: ConnectInto<DtyBuffer<DtyInteger>>>(&mut self, key: P) -> P::Output {
        let (pin, result) = connected_pin(format!("key_{}", self.keys.len()), key);
        self.keys.push(pin);
        result
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.keys
            .iter()
            .map(|key| key.name.as_str())
            .chain(["values"])
            .map(|name| {
                OutputPinSpec::new(name, DtyBuffer::<DtyInteger>::data_type()).with_produces(vec![
                    (
                        MemberPath::root(),
                        Produces::Fixed(Encoding::Integer(IntWidth::U32)),
                    ),
                ])
            })
            .collect()
    }
}

impl IntoIrNode for DtnSortByKeys {
    fn into_node(self) -> IrNode {
        IrNode::SortByKeys(self)
    }
}

impl TypedDataNode for DtnSortByKeys {
    type Outputs = OutputPins;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data_graph::DataGraph;
    use crate::ir::DtnParameterDyn;

    /// A sort by (cell, element id) whose sorted values a graph outputs
    /// codegens, both key words reaching the op.
    #[test]
    fn a_sort_by_two_key_words_codegens() {
        let mut graph = DataGraph::new();
        let buffer = || DtyBuffer::<DtyInteger>::data_type();
        let mut sort = DtnSortByKeys::new();
        for position in 0..2 {
            sort.add_key_word(graph.add_node(DtnParameterDyn::new(position, buffer())))
                .unwrap();
        }
        sort.values
            .connect(graph.add_node(DtnParameterDyn::new(2, buffer())))
            .unwrap();
        let sorted = graph.add_node(sort);
        graph.set_output(sorted.output_pin_named("values").unwrap());
        let module = crate::test_utils::compile_blocking(Box::new(graph)).unwrap();
        let sort = module
            .entry_function()
            .code
            .operations
            .iter()
            .find_map(|operation| match operation {
                Operation::SortByKeys(sort) => Some(sort),
                _ => None,
            })
            .unwrap();
        assert_eq!(sort.keys.len(), 2);
    }
}
