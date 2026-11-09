use crate::data_graph::{DataNode, DynOutputNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinAddress, OutputPinSpec, StaticPinKind, TypedAtConstruction};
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
/// truth `into_node` bakes into the erased `DtnConstantDyn`.
impl<V: TypedValue + std::fmt::Debug> DtnConstant<V>
where
    V::DataType: WithDataType,
{
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", V::DataType::data_type())]
    }
}

impl<V: TypedValue + std::fmt::Debug> IntoIrNode for DtnConstant<V>
where
    V::DataType: StaticPinKind + WithDataType,
{
    fn into_node(self) -> IrNode {
        IrNode::Constant(DtnConstantDyn::new(self.value.into_value()))
    }
}

/// A fixed value whose type is only known at runtime - unlike its two sibling
/// `Dtn*Dyn` sources it needs no `data_type` field, since a `Value` already
/// carries its own. Also the erased payload the typed `DtnConstant<V>` bakes.
#[derive(Debug, Clone, DataNode)]
pub struct DtnConstantDyn {
    pub value: Value,
}

impl DtnConstantDyn {
    pub fn new(value: Value) -> Self {
        Self { value }
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.data_type())]
    }
}

/// Goes into either graph with a plain `add_node`, like every other node - the
/// typed `DtnConstant<V>` is the statically-known form of the same thing.
impl TypedDataNode for DtnConstantDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let data_type = self.data_type();
        let index = graph.add_erased_node(IrNode::Constant(self));
        OutputPin::new_typed(OutputPinAddress::new(index), data_type)
    }
}

impl DynOutputNode for DtnConstantDyn {
    fn data_type(&self) -> DataType {
        DataType::of_value(&self.value)
    }
}

impl<V: TypedValue + std::fmt::Debug + Clone> TypedDataNode for DtnConstant<V>
where
    V::DataType: StaticPinKind + WithDataType,
{
    type Outputs = OutputPin<V::DataType>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let index = graph.add_erased_node(self.into_node());
        OutputPin::new(OutputPinAddress::new(index))
    }
}
