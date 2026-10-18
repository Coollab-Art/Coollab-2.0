use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{
    InputPin, OutputPin, OutputPinAddress, OutputPinSpec, StaticPinKind, TypedAtConstruction,
};
use derivative::Derivative;
use runtime::operations::prelude::*;
use std::marker::PhantomData;

/// The erased `Convert` payload stored in the graph: converts its input value to
/// `to`. Built via the typed `DtnConvertTo<To>`. The conversion itself lives
/// in `convert_value` (runtime); `codegen` rejects an unsupported `from -> to`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct ConvertNode {
    pub input: InputPin<TypedAtConstruction>,
    pub to: DataType,
}

impl ConvertNode {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.to)]
    }
}

/// Converts a value to `To`. Build like any node - `new_from` takes the input's
/// data type (a convert has no fixed `From`; it accepts whatever it's given),
/// then wire the `input` pin:
/// ```ignore
/// let mut convert = DtnConvertTo::<DtyVec2>::new_from(producer.data_type());
/// convert.input.connect(producer)?;
/// let converted = graph.add_node(convert);
/// ```
/// Whether the `from -> to` conversion is supported is validated at codegen time
/// (`is_convertible`). When the target type is only known at runtime, reify it
/// with `convert_to` (compiler-frontend). See `120-Convert Redesign.md`.
#[derive(Derivative, DataNode)]
#[derivative(Debug, Clone)]
#[data_node(no_default)]
pub struct DtnConvertTo<To: WithDataType> {
    pub input: InputPin<TypedAtConstruction>,
    to: PhantomData<To>,
}

impl<To: WithDataType> DtnConvertTo<To> {
    pub fn new_from(from: DataType) -> Self {
        Self {
            input: InputPin::new_typed("input", from),
            to: PhantomData,
        }
    }
}

/// One producer pin in, one `To`-typed output - the same `To::DATA_TYPE`
/// `into_node` bakes into the erased `ConvertNode`.
impl<To: WithDataType> DtnConvertTo<To> {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", To::DATA_TYPE)]
    }
}

impl<To: WithDataType + StaticPinKind> IntoIrNode for DtnConvertTo<To> {
    fn into_node(self) -> IrNode {
        IrNode::Convert(ConvertNode {
            input: self.input,
            to: To::DATA_TYPE,
        })
    }
}

impl<To: WithDataType + StaticPinKind> TypedDataNode for DtnConvertTo<To> {
    type Outputs = OutputPin<To>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        let index = graph.add_erased_node(self.into_node());
        OutputPin::new(OutputPinAddress::new(index))
    }
}
