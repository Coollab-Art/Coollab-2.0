use crate::data_graph::{DataNode, DynOutputNode, ErasedDataNode, TypedDataNode};
use crate::ir::{IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinAddress, OutputPinSpec, TypedAtConstruction};
use runtime::operations::NoneWarning;
use runtime::operations::prelude::*;
use utils::{Result, internal_error};

/// What a missing value (a file not picked yet) does: `some` runs with the
/// value `option` holds, `none` with nothing when it holds none. Each is its
/// own compilation unit, and both return the node's output.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnMatchOption {
    pub label: Option<String>,
    pub option: InputPin<TypedAtConstruction>,
    some: Box<dyn ErasedDataNode>,
    none: Box<dyn ErasedDataNode>,
    output: DataType,
    /// What taking `none` degrades, said as a warning.
    pub none_warning: Option<NoneWarning>,
}

impl DtnMatchOption {
    /// A match on a `DtyOption<Inner>`: `some` takes an `Inner`, and both
    /// return an `Output`.
    pub fn new<Inner: WithDataType, Output: WithDataType>(
        some: Box<dyn ErasedDataNode>,
        none: Box<dyn ErasedDataNode>,
    ) -> Self {
        Self {
            label: None,
            option: InputPin::new_typed("option", DtyOption::<Inner>::data_type()),
            some,
            none,
            output: Output::data_type(),
            none_warning: None,
        }
    }

    /// The type of the value, which `some` takes.
    pub fn inner(&self) -> Result<DataType> {
        match self.option.data_type() {
            DataType::Option(inner) => Ok(*inner),
            other => Err(internal_error!("a match on an option reads a {other:?}")),
        }
    }

    pub fn some(&self) -> &dyn ErasedDataNode {
        self.some.as_ref()
    }

    pub fn none(&self) -> &dyn ErasedDataNode {
        self.none.as_ref()
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.output.clone())]
    }
}

impl DynOutputNode for DtnMatchOption {
    fn data_type(&self) -> DataType {
        self.output.clone()
    }
}

impl TypedDataNode for DtnMatchOption {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let data_type = self.output.clone();
        let index = graph.add_erased_node(IrNode::MatchOption(Box::new(self)));
        OutputPin::new_typed(OutputPinAddress::new(index), data_type)
    }
}
