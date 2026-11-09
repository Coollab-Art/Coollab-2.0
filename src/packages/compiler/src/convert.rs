//! Inserting a conversion node when the target type is only known at runtime -
//! a reflected UBO field's type, an ISF input's. The compile-time counterpart is
//! `DtnConvertTo::<DtyX>::new` spelled directly. Conversions are always explicit
//! graph nodes; nothing here is ever applied implicitly by a `connect`. See
//! `120-Convert Redesign.md`.

use crate::ir::{DtnConvertTo, IrGraph};
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use utils::{Result, internal_error};

/// `producer` itself when it already has type `to`, else `convert_to`. What a
/// caller wiring a producer into a typed slot wants - a UBO field, an ISF input -
/// since a same-type "conversion" would be a no-op node in the graph.
pub fn convert_to_if_needed(
    graph: &mut IrGraph,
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
        /// reifies the `DataType` into the statically-typed node. Errs on a
        /// non-value target (there is no conversion *to* an `Image`, a
        /// `Shader`, ...).
        pub fn convert_to(
            graph: &mut IrGraph,
            producer: impl IntoOutputPin,
            to: DataType,
        ) -> Result<OutputPin<TypedAtConstruction>> {
            let producer = producer.into_output_pin();
            let from = producer.data_type();
            Ok(match to {
                $(
                    DataType::$variant => pastey::paste! {{
                        let mut convert = DtnConvertTo::<[<Dty $variant>]>::new_from(from);
                        convert.input.connect(producer)?;
                        graph.add_node(convert).into_output_pin()
                    }},
                )*
                DataType::Image
                | DataType::Depth
                | DataType::Bytes
                | DataType::UniformBuffer
                | DataType::StorageBuffer
                | DataType::Buffer
                | DataType::MultiChannelBuffer
                | DataType::Shader
                | DataType::RenderPipeline
                | DataType::ComputePipeline
                | DataType::BindGroupLayout
                | DataType::Sampler
                | DataType::IndexBuffer
                | DataType::VertexBuffer
                | DataType::ColorAttachment
                | DataType::DepthStencilAttachment
                | DataType::FontSystem
                | DataType::TextLayout
                | DataType::GlyphInfoMap
                | DataType::Option(_) => {
                    return Err(internal_error!("cannot convert a value to {to:?}"));
                }
            })
        }
    };
}
values::for_each_value_variant!(define_convert_to);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::DtnConstant;
    use utils::ImageSize;
    use values::prelude::{FloatValue, ImageSizeValue};

    /// `convert_to_if_needed` inserts the explicit convert a differently-typed
    /// producer needs, and passes a matching one through untouched.
    #[test]
    fn convert_to_if_needed_converts_only_when_needed() {
        let mut graph = IrGraph::new();
        let size = graph
            .add_node(DtnConstant::new(ImageSizeValue(
                ImageSize::new(1, 1).unwrap(),
            )))
            .into_output_pin();
        let converted = convert_to_if_needed(&mut graph, size.clone(), DataType::Vec2).unwrap();
        assert_eq!(converted.data_type(), DataType::Vec2);
        assert_ne!(converted.address, size.address);

        let float = graph
            .add_node(DtnConstant::new(FloatValue(0.0)))
            .into_output_pin();
        let untouched = convert_to_if_needed(&mut graph, float.clone(), DataType::Float).unwrap();
        assert_eq!(untouched.address, float.address);
    }

    /// `convert_to` reifies a runtime `DataType` into the statically-typed
    /// `DtnConvertTo` node - same graph shape as spelling the type at compile
    /// time.
    #[test]
    fn convert_to_reifies_the_runtime_data_type() {
        let mut graph = IrGraph::new();
        let producer = graph
            .add_node(DtnConstant::new(ImageSizeValue(
                ImageSize::new(1, 1).unwrap(),
            )))
            .into_output_pin();
        let converted = convert_to(&mut graph, producer.clone(), DataType::Vec2).unwrap();
        assert_eq!(converted.data_type(), DataType::Vec2);
        assert_ne!(converted.address, producer.address);
    }

    #[test]
    fn convert_to_a_non_value_type_errors() {
        let mut graph = IrGraph::new();
        let producer = graph
            .add_node(DtnConstant::new(FloatValue(0.0)))
            .into_output_pin();
        assert!(convert_to(&mut graph, producer, DataType::Image).is_err());
    }
}
