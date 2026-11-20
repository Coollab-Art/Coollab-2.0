//! Inserting a conversion DataNode when the target type is only known at runtime -
//! the kind a uniform field stores, the type of the input a subtype or a wire
//! feeds. The compile-time counterpart is `DtnConvertTo::<DtyX>::new_from`
//! spelled directly. Conversions are always explicit DataNodes; a `connect`
//! that accepts a subtype only lets `insert_conversions` add one. See
//! `120-Convert Redesign.md`.

use crate::data_graph::GraphBuilder;
use crate::ir::DtnConvertTo;
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use slots::{AlphaRemoval, FitToDomain, KindConversion};
use utils::{Result, internal_error};

/// Inserts a `DtnConvertTo` converting `producer` to `to` the one way there
/// is - a subtype's, or into the kind a shader stores it as.
pub fn convert_to(
    graph: &mut impl GraphBuilder,
    producer: impl IntoOutputPin,
    to: DataType,
) -> Result<OutputPin<TypedAtConstruction>> {
    let producer = producer.into_output_pin();
    let kind = canonical_kind_conversion(&producer.data_type(), &to);
    convert_as(
        graph,
        producer,
        to,
        ValueConversion {
            kind: Some(kind),
            ..ValueConversion::default()
        },
    )
}

/// The parts of a value conversion, as `OpConvert` applies them: a wire's
/// `slots::Conversion`, its domain fit bound to the target's domain.
#[derive(Debug, Clone, Copy, Default)]
pub struct ValueConversion {
    pub kind: Option<KindConversion>,
    pub alpha: Option<AlphaRemoval>,
    pub domain: Option<FitToDomain>,
}

macro_rules! define_convert_as {
    ($($variant:ident => $value:ty, $meta:ty;)*) => {
        /// Inserts a `DtnConvertTo` converting `producer` to `to` as
        /// `conversion` says, for a target type only known at runtime (e.g.
        /// a reflected UBO field) - reifies the `DataType` into the
        /// statically-typed DataNode. Errs on a non-value target (there is no
        /// conversion *to* an `Image`, a `Shader`, ...).
        pub fn convert_as(
            graph: &mut impl GraphBuilder,
            producer: impl IntoOutputPin,
            to: DataType,
            conversion: ValueConversion,
        ) -> Result<OutputPin<TypedAtConstruction>> {
            let producer = producer.into_output_pin();
            let from = producer.data_type();
            $(
                if to == pastey::paste! { DataType::[<$variant:snake:upper>] } {
                    let mut convert = pastey::paste! { DtnConvertTo::<[<Dty $variant>]>::new_from(from) };
                    convert.kind = conversion.kind;
                    convert.alpha = conversion.alpha;
                    convert.domain = conversion.domain;
                    convert.input.connect(producer)?;
                    return Ok(graph.add_node(convert).into_output_pin());
                }
            )*
            Err(internal_error!("cannot convert a value to {to:?}"))
        }
    };
}
slots::for_each_value_variant!(define_convert_as);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::DtnConstant;
    use crate::ir::IrGraph;
    use slots::prelude::{ImageSizeValue, NumberValue};
    use utils::ImageSize;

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
