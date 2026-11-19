//! Inserting a conversion DataNode when the target type is only known at runtime -
//! the kind a uniform field stores, the number an ISF size expression reads.
//! The compile-time counterpart is `DtnConvertTo::<DtyX>::new` spelled
//! directly. Conversions are always explicit
//! DataNodes; nothing here is ever applied implicitly by a `connect`. See
//! `120-Convert Redesign.md`.

use crate::data_graph::GraphBuilder;
use crate::ir::DtnConvertTo;
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use utils::{Result, internal_error};

/// `producer` itself when it already has type `to`, else `convert_to`. What a
/// caller wiring a producer into a typed pin wants - an ISF size expression's -
/// since a same-type "conversion" would be a no-op DataNode in the graph.
pub fn convert_to_if_needed(
    graph: &mut impl GraphBuilder,
    producer: impl IntoOutputPin,
    to: DataType,
) -> Result<OutputPin<TypedAtConstruction>> {
    let producer = producer.into_output_pin();
    if producer.data_type() == to {
        Ok(producer)
    } else {
        convert_to(graph, producer, to)
    }
}

macro_rules! define_convert_to {
    ($($variant:ident => $value:ty, $meta:ty;)*) => {
        /// Inserts an `DtnConvertTo` node converting `producer` to `to`, for a
        /// target type only known at runtime (e.g. a reflected UBO field) -
        /// reifies the `DataType` into the statically-typed DataNode. Errs on a
        /// non-value target (there is no conversion *to* an `Image`, a
        /// `Shader`, ...).
        pub fn convert_to(
            graph: &mut impl GraphBuilder,
            producer: impl IntoOutputPin,
            to: DataType,
        ) -> Result<OutputPin<TypedAtConstruction>> {
            let producer = producer.into_output_pin();
            let from = producer.data_type();
            $(
                if to == pastey::paste! { DataType::[<$variant:snake:upper>] } {
                    let mut convert = pastey::paste! { DtnConvertTo::<[<Dty $variant>]>::new_from(from) };
                    convert.input.connect(producer)?;
                    return Ok(graph.add_node(convert).into_output_pin());
                }
            )*
            Err(internal_error!("cannot convert a value to {to:?}"))
        }
    };
}
slots::for_each_value_variant!(define_convert_to);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::DtnConstant;
    use crate::ir::IrGraph;
    use slots::prelude::{ImageSizeValue, NumberValue};
    use utils::ImageSize;

    /// `convert_to_if_needed` inserts the explicit convert a differently-typed
    /// producer needs, and passes a matching one through untouched.
    #[test]
    fn convert_to_if_needed_converts_only_when_needed() {
        let mut graph = IrGraph::new();
        let size = graph
            .add_node(DtnConstant::new(ImageSizeValue(ImageSize::ONE_PIXEL)))
            .into_output_pin();
        let converted = convert_to_if_needed(&mut graph, size.clone(), DataType::VECTOR2).unwrap();
        assert_eq!(converted.data_type(), DataType::VECTOR2);
        assert_ne!(converted.address, size.address);

        let float = graph
            .add_node(DtnConstant::new(NumberValue(0.0)))
            .into_output_pin();
        let untouched = convert_to_if_needed(&mut graph, float.clone(), DataType::NUMBER).unwrap();
        assert_eq!(untouched.address, float.address);
    }

    /// `convert_to` reifies a runtime `DataType` into the statically-typed
    /// `DtnConvertTo` node - same graph shape as spelling the type at compile
    /// time.
    #[test]
    fn convert_to_reifies_the_runtime_data_type() {
        let mut graph = IrGraph::new();
        let producer = graph
            .add_node(DtnConstant::new(ImageSizeValue(ImageSize::ONE_PIXEL)))
            .into_output_pin();
        let converted = convert_to(&mut graph, producer.clone(), DataType::VECTOR2).unwrap();
        assert_eq!(converted.data_type(), DataType::VECTOR2);
        assert_ne!(converted.address, producer.address);
    }

    #[test]
    fn convert_to_a_non_value_type_errors() {
        let mut graph = IrGraph::new();
        let producer = graph
            .add_node(DtnConstant::new(NumberValue(0.0)))
            .into_output_pin();
        assert!(convert_to(&mut graph, producer, DataType::IMAGE).is_err());
    }
}
