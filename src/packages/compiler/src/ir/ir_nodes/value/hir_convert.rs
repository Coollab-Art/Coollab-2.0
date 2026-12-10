use crate::hir_graph::{DataOutputNode, HirNode, TypedHirNode};
use crate::ir::{IntoIrNode, IrGraph, IrNode};
use crate::pin::{InputPin, OutputPin, OutputPinSpec, StaticPinKind, TypedAtConstruction};
use derivative::Derivative;
use runtime::operations::prelude::*;
use slots::{AcceptedEncodings, ResolvedConversion, SlotType, ValueTypeStep};
use std::marker::PhantomData;
use utils::{OptionExt, Result};

/// [`HirConvertTo`] for a `to` known only at runtime - a reflected uniform field's, the input a
/// wire feeds, a colour without alpha as much as one with - and the erased payload the typed one
/// bakes: converts its input value to `to`, as `OpConvert` does. Inserted by `convert_with`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirConvertDyn {
    pub input: InputPin<TypedAtConstruction>,
    pub to: DataType,
    pub conversion: ResolvedConversion,
}

impl HirConvertDyn {
    /// Converts a value of `from` to `to` the one way the compiler does by itself, as
    /// [`HirConvertTo::new_from`] does.
    pub fn new_from(from: DataType, to: DataType) -> Self {
        let step = implicit_value_type_step(&from, &to);
        Self {
            // It converts whatever arrives.
            input: InputPin::new_typed("input", from).with_part_accepts(AcceptedEncodings::Any),
            to,
            conversion: ResolvedConversion::of_value_type_step(step),
        }
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", self.to.clone()).producing_cpu_values()]
    }
}

impl TypedHirNode for HirConvertDyn {
    type Outputs = OutputPin<TypedAtConstruction>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}

impl IntoIrNode for HirConvertDyn {
    fn into_node(self) -> IrNode {
        IrNode::Convert(self)
    }
}

impl DataOutputNode for HirConvertDyn {
    fn data_type(&self) -> DataType {
        self.to.clone()
    }
}

/// Converts a value to `To`: its alpha removed, its ValueType converted, fitted
/// into a domain, as its `conversion` says. Build like any HirNode -
/// `new_from` takes the input's data type (a convert has no fixed `From`; it
/// accepts whatever it's given) and converts the one way the compiler does
/// by itself, a subtype's, a number read as a length or into the ValueType a shader stores it
/// as; set
/// `conversion` for any other, then wire the `input` pin:
/// ```ignore
/// let mut rounded = HirConvertTo::<DtyInteger>::new_from(DataType::NUMBER);
/// rounded.conversion = ResolvedConversion::of_reading(WireReading::NumberToInteger(Rounding::Ceil));
/// rounded.input.connect(producer)?;
/// let rounded = graph.add_node(rounded);
/// ```
/// Whether its ValueType step converts between the two types is validated at
/// codegen time (`verify_value_type_step`). When the target type is only known at
/// runtime, it is a `HirConvertDyn`, which `convert_with` inserts. See `120-Convert Redesign.md`.
#[derive(Derivative, HirNode)]
#[derivative(Debug, Clone)]
#[hir_node(no_default)]
pub struct HirConvertTo<To: WithDataType> {
    pub input: InputPin<TypedAtConstruction>,
    pub conversion: ResolvedConversion,
    to: PhantomData<To>,
}

impl<To: WithDataType> HirConvertTo<To> {
    /// Converts a value of `from` as a new wire does (`ValueTypeStep::between`): a
    /// time in seconds, a number true above a half. An internal error where
    /// no wire converts the one into the other.
    pub fn as_a_wire_reads(from: DataType) -> Result<Self> {
        let to = To::data_type();
        let step = (from.as_slot().and_then(SlotType::single_value_type))
            .zip(to.as_slot().and_then(SlotType::single_value_type))
            .and_then(|(from_value_type, to_value_type)| {
                ValueTypeStep::between(from_value_type, to_value_type)
            })
            .with_internal_context(|| format!("no wire reads a {from:?} as a {to:?}"))?;
        Ok(Self {
            conversion: ResolvedConversion::of_value_type_step(step),
            ..Self::new_from(from)
        })
    }

    pub fn new_from(from: DataType) -> Self {
        let HirConvertDyn {
            input, conversion, ..
        } = HirConvertDyn::new_from(from, To::data_type());
        Self {
            input,
            conversion,
            to: PhantomData,
        }
    }
}

/// One producer pin in, one `To`-typed output - the same `To::data_type()`
/// `into_node` bakes into the erased `HirConvertDyn`.
impl<To: WithDataType> HirConvertTo<To> {
    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("output", To::data_type()).producing_cpu_values()]
    }
}

impl<To: WithDataType + StaticPinKind> IntoIrNode for HirConvertTo<To> {
    fn into_node(self) -> IrNode {
        IrNode::Convert(HirConvertDyn {
            input: self.input,
            to: To::data_type(),
            conversion: self.conversion,
        })
    }
}

impl<To: WithDataType + StaticPinKind> TypedHirNode for HirConvertTo<To> {
    type Outputs = OutputPin<To>;
    fn expand_into(self, graph: &mut IrGraph) -> Self::Outputs {
        graph.add_atomic(self)
    }
}
