use crate::ir::{
    DataNode, IntoIrNode, IrGraph, IrNode, OutputPin, OutputPinAddress, OutputPinSpec,
    StaticPinKind, TypedDataNode,
};
use derivative::Derivative;
use runtime::operations::prelude::*;
use values::prelude::Value;

/// A fixed value baked into the graph. Generic over the value type so `add_node`
/// infers the output data type (`DtnConstant::new(PathValue::new(..))` ->
/// `OutputPin<Path>`).
#[derive(Derivative, DataNode)]
#[derivative(Debug, Clone)]
pub struct DtnConstant<V: TypedValue + std::fmt::Debug>
where
    V::DataType: WithDataType,
{
    pub value: V,
}

impl<V: TypedValue + std::fmt::Debug> DtnConstant<V>
where
    V::DataType: WithDataType,
{
    pub fn new(value: V) -> Self {
        Self { value }
    }
}

/// A source: no inputs, one output typed by `V` - the same single source of
/// truth `into_node` bakes into the erased `ConstantSource`.
impl<V: TypedValue + std::fmt::Debug> DtnConstant<V>
where
    V::DataType: WithDataType,
{
    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", V::DataType::DATA_TYPE)]
    }
}

impl<V: TypedValue + std::fmt::Debug> IntoIrNode for DtnConstant<V>
where
    V::DataType: StaticPinKind + WithDataType,
{
    fn into_node(self) -> IrNode {
        IrNode::Constant(ConstantSource {
            value: self.value.into_value(),
        })
    }
}

/// The erased `Constant` payload stored in the graph: a fixed value, its
/// data type recovered from the value. Built via the typed `DtnConstant<V>`.
#[derive(Debug, Clone, DataNode)]
pub struct ConstantSource {
    pub value: Value,
}

impl ConstantSource {
    /// Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new(
            "output",
            DataType::of_value(&self.value),
        )]
    }
}

impl<V: TypedValue + std::fmt::Debug + Clone> TypedDataNode for DtnConstant<V>
where
    V::DataType: StaticPinKind + WithDataType,
{
    type Outputs = OutputPin<V::DataType>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let index = graph.push(self.into_node());
        OutputPin::new(OutputPinAddress::new(index))
    }
}
