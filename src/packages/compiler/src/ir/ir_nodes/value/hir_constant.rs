use crate::hir_graph::{DynOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{OutputPin, OutputPinSpec, PinType, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use slots::prelude::Value;

/// A fixed value baked into the graph. Generic over the value type so `add_node`
/// infers the output data type (`HirConstant::new(PathValue::new(..))` ->
/// `OutputPin<Path>`).
#[derive(Derivative, HirNode)]
#[derivative(Debug, Clone)]
pub struct HirConstant<V: TypedValue + std::fmt::Debug>
where
    V::DataType: WithDataType,
{
    pub value: V,
}

impl<V: TypedValue + std::fmt::Debug> HirConstant<V>
where
    V::DataType: WithDataType,
{
    pub fn new(value: V) -> Self {
        Self { value }
    }
}

/// A source: no inputs, one output typed by `V` - the same single source of
/// truth `into_node` bakes into the erased `HirConstantDyn`.
impl<V: TypedValue + std::fmt::Debug> HirConstant<V>
where
    V::DataType: WithDataType,
{
    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", V::DataType::data_type()).producing_cpu_values()]
    }
}

impl<V: TypedValue + std::fmt::Debug> IntoIrNode for HirConstant<V>
where
    V::DataType: StaticPinKind + WithDataType,
{
    fn into_node(self) -> IrNode {
        IrNode::Constant(HirConstantDyn::new(self.value.into_value()))
    }
}

/// A fixed value whose type is only known at runtime - unlike its two sibling
/// `Hir*Dyn` sources it needs no `data_type` field, since a `Value` already
/// carries its own. Also the erased payload the typed `HirConstant<V>` bakes.
#[derive(Debug, Clone, HirNode)]
pub struct HirConstantDyn {
    pub value: Value,
}

impl HirConstantDyn {
    pub fn new(value: Value) -> Self {
        Self { value }
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.pin_type()).producing_cpu_values()]
    }
}

/// Goes into either graph with a plain `add_node`, like every other HirNode - the
/// typed `HirConstant<V>` is the statically-known form of the same thing.
impl TypedHirNode for HirConstantDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirConstantDyn {
    fn into_node(self) -> IrNode {
        IrNode::Constant(self)
    }
}

impl DynOutputNode for HirConstantDyn {
    fn pin_type(&self) -> PinType {
        DataType::of_value(&self.value).into()
    }
}

impl<V: TypedValue + std::fmt::Debug + Clone> TypedHirNode for HirConstant<V>
where
    V::DataType: StaticPinKind + WithDataType,
{
    type Outputs = OutputPin<V::DataType>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
