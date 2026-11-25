use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, OutputPins};
use runtime::operations::prelude::*;
use slots::{Accepts, Encoding, IntWidth, MemberPath, Produces};

/// What every buffer a sort reads and outputs holds: `OpSortByKeys` sorts
/// `u32`s alone, and the compiler refuses a buffer it knows holds others.
const U32: Encoding = Encoding::Integer(IntWidth::U32);

/// `values` sorted by its key words on the GPU (`OpSortByKeys`, whose doc
/// says how). An output per key word output sorted, `key_N` (N its position
/// among the key words), then `values`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnSortByKeys {
    pub label: Option<String>,
    /// The most significant first.
    #[data_node(pin_in = "key")]
    pub(crate) keys: Vec<KeyWordSlot>,
    pub values: InputPin<DtyBuffer<DtyInteger>>,
}

/// A key word of a `DtnSortByKeys`, its pin with what the op is told of it.
#[derive(Debug, Clone)]
pub(crate) struct KeyWordSlot {
    pub(crate) key: InputPin<DtyBuffer<DtyInteger>>,
    pub(crate) bits: KeyBits,
    pub(crate) output: KeyWordOutput,
}

impl DtnSortByKeys {
    /// A sort by `key`, its most significant key word.
    pub fn new(
        key: OutputPin<DtyBuffer<DtyInteger>>,
        bits: KeyBits,
        output: KeyWordOutput,
    ) -> Self {
        let mut sort = dtn_sort_by_keys_with_pins!({
            label: None,
            keys: Vec::new(),
        });
        sort.values = sort.values.with_accepts(Accepts::List(vec![U32]));
        sort.add_key_word(key, bits, output);
        sort
    }

    /// Sorts by `key` too, less significant than the key words added
    /// before.
    pub fn add_key_word(
        &mut self,
        key: OutputPin<DtyBuffer<DtyInteger>>,
        bits: KeyBits,
        output: KeyWordOutput,
    ) {
        let mut pin = InputPin::new(format!("key_{}", self.keys.len()))
            .with_accepts(Accepts::List(vec![U32]));
        pin.connect(key);
        self.keys.push(KeyWordSlot {
            key: pin,
            bits,
            output,
        });
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        self.keys
            .iter()
            .filter(|word| word.output == KeyWordOutput::Returned)
            .map(|word| word.key.name.as_str())
            .chain(["values"])
            .map(|name| {
                OutputPinSpec::new(name, DtyBuffer::<DtyInteger>::data_type())
                    .with_produces(vec![(MemberPath::root(), Produces::Fixed(U32))])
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
    use crate::ir::{DtnConstant, DtnParameterDyn, DtnZeroedBuffer};
    use crate::test_utils::compile_blocking;
    use slots::prelude::IntegerValue;

    /// The sort of a grid: by (cell, element id), the cells below the
    /// capacity and wanted sorted, the element ids - a running birth count,
    /// of all their bits - only sorted by.
    fn grid_sort(graph: &mut DataGraph) -> DtnSortByKeys {
        let mut buffer = |position| {
            graph
                .add_node(DtnParameterDyn::new(
                    position,
                    DtyBuffer::<DtyInteger>::data_type(),
                ))
                .try_typed::<DtyBuffer<DtyInteger>>()
                .unwrap()
        };
        let mut sort =
            DtnSortByKeys::new(buffer(0), KeyBits::BelowCapacity, KeyWordOutput::Returned);
        sort.add_key_word(buffer(1), KeyBits::All, KeyWordOutput::Omitted);
        sort.values.connect(buffer(2));
        sort
    }

    /// A sort by (cell, element id) whose sorted values a graph outputs
    /// codegens, both key words reaching the op.
    #[test]
    fn a_sort_by_two_key_words_codegens() {
        let mut graph = DataGraph::new();
        let sort = grid_sort(&mut graph);
        let sorted = graph.add_node(sort);
        graph.set_output(sorted.output_pin_named("values").unwrap());
        let module = compile_blocking(Box::new(graph)).unwrap();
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

    /// A sort keyed by a buffer of `i32`s is refused when compiling: a signed
    /// key would sort its negatives after its positives, and no IrNode
    /// converts a buffer. One of `u32`s compiles.
    #[test]
    fn a_key_word_known_not_of_u32s_is_refused() {
        for (element, compiles) in [(IntWidth::I32, false), (IntWidth::U32, true)] {
            let mut graph = DataGraph::new();
            let mut zeroed = DtnZeroedBuffer::new(Encoding::Integer(element)).unwrap();
            zeroed
                .length
                .connect(graph.add_node(DtnConstant::new(IntegerValue(4))));
            let keys = graph
                .add_node(zeroed)
                .try_typed::<DtyBuffer<DtyInteger>>()
                .unwrap();
            let mut sort = DtnSortByKeys::new(keys.clone(), KeyBits::All, KeyWordOutput::Omitted);
            sort.values.connect(keys);
            let sorted = graph.add_node(sort);
            graph.set_output(sorted.output_pin_named("values").unwrap());
            assert_eq!(
                compile_blocking(Box::new(graph)).is_ok(),
                compiles,
                "keys of {element:?}"
            );
        }
    }

    /// Only the key words wanted sorted are outputs, the values always.
    #[test]
    fn a_key_word_only_sorted_by_is_no_output() {
        let mut graph = DataGraph::new();
        let sort = grid_sort(&mut graph);
        let names: Vec<String> = sort
            .output_pin_specs()
            .into_iter()
            .map(|spec| spec.name)
            .collect();
        assert_eq!(names, ["key_0", "values"]);
    }
}
