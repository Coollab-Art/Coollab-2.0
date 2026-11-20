use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use slots::{AlphaRemoval, FitToDomain, KindConversion};
use std::marker::PhantomData;

/// The erased `Convert` payload stored in the graph: converts its input value to
/// `to`, as `OpConvert` does. Built via the typed `DtnConvertTo<To>`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct ConvertNode {
    pub input: InputPin<TypedAtConstruction>,
    pub to: DataType,
    pub kind: Option<KindConversion>,
    pub alpha: Option<AlphaRemoval>,
    pub domain: Option<FitToDomain>,
}

impl ConvertNode {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.to.clone())]
    }
}

/// Converts a value to `To`: its alpha removed, its kind converted, fitted
/// into a domain, each part as its field says (`slots::Conversion`). Build
/// like any DataNode - `new_from` takes the input's data type (a convert has
/// no fixed `From`; it accepts whatever it's given) and converts the one way
/// there is, a subtype's or into the kind a shader stores it as; set `kind`
/// for any other, then wire the `input` pin:
/// ```ignore
/// let mut rounded = DtnConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
/// rounded.kind = Some(KindConversion::NumberToInteger(Rounding::Ceil));
/// rounded.input.connect(producer)?;
/// let rounded = graph.add_node(rounded);
/// ```
/// Whether a subtype or stored conversion exists is validated at codegen
/// time (`is_convertible`). When the target type is only known at runtime,
/// reify it with `convert_to`. See `120-Convert Redesign.md`.
#[derive(Derivative, DataNode)]
#[derivative(Debug, Clone)]
#[data_node(no_default)]
pub struct DtnConvertTo<To: WithDataType> {
    pub input: InputPin<TypedAtConstruction>,
    pub kind: Option<KindConversion>,
    pub alpha: Option<AlphaRemoval>,
    pub domain: Option<FitToDomain>,
    to: PhantomData<To>,
}

impl<To: WithDataType> DtnConvertTo<To> {
    pub fn new_from(from: DataType) -> Self {
        let kind = canonical_kind_conversion(&from, &To::data_type());
        Self {
            input: InputPin::new_typed("input", from),
            kind: Some(kind),
            alpha: None,
            domain: None,
            to: PhantomData,
        }
    }
}

/// One producer pin in, one `To`-typed output - the same `To::data_type()`
/// `into_node` bakes into the erased `ConvertNode`.
impl<To: WithDataType> DtnConvertTo<To> {
    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", To::data_type())]
    }
}

impl<To: WithDataType + StaticPinKind> IntoIrNode for DtnConvertTo<To> {
    fn into_node(self) -> IrNode {
        IrNode::Convert(ConvertNode {
            input: self.input,
            to: To::data_type(),
            kind: self.kind,
            alpha: self.alpha,
            domain: self.domain,
        })
    }
}

impl<To: WithDataType + StaticPinKind> TypedDataNode for DtnConvertTo<To> {
    type Outputs = OutputPin<To>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
