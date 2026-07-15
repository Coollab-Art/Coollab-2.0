//! Wires collected uniform producers into an `IrnUniformBuffer`, inserting the
//! generic `IrnConvertTo` nodes bridging logical producers (a `Bool`, an
//! `ImageSize`, ...) to the shader's representation types.

use compiler_backend::ir::{
    IntoOutputPin, IrNodeView, IrnConvertTo, IrnGraph, IrnUniformBuffer, OutputPin,
    TypedAtConstruction,
};
use runtime::operations::prelude::{DataType, dtype, is_convertible};
use utils::Result;

/// A UBO field name paired with the producer that feeds it. Collected while
/// building the shader source (before the block is reflected); wired into the
/// `IrnUniformBuffer` afterwards via `connect_uniforms`.
pub type UniformProducers = Vec<(String, OutputPin<TypedAtConstruction>)>;

/// Feeds each producer into the UBO field of the same name, bridging a
/// differently-typed producer through an inserted `IrnConvertTo` node. Errs
/// when a field name is unknown or no conversion to its type exists.
pub fn connect_uniforms(
    graph: &mut IrnGraph,
    ubo: &mut IrnUniformBuffer,
    uniforms: UniformProducers,
) -> Result<()> {
    for (field_name, producer) in uniforms {
        let pin = ubo.input_pin(&field_name)?;
        let field_type = pin.data_type();
        let producer = if producer.data_type() == field_type {
            producer
        } else if is_convertible(producer.data_type(), field_type) {
            convert_to(graph, producer, field_type)?
        } else {
            return Err(format!(
                "uniform field '{field_name}' expects {field_type:?} but got a {:?} producer, and no conversion exists",
                producer.data_type()
            )
            .into());
        };
        pin.connect(producer)?;
    }
    Ok(())
}

/// One `convert_to` match-arm body. Dispatched per variant because `Enum` has
/// no nullary `dtype` marker (`dtype::Enum<E>` names its concrete Rust enum,
/// unknowable from a runtime `DataType`) - and no conversion targets an enum
/// anyway (`is_convertible` only ever has `Enum` as a source), so it errors
/// like the non-value types. See `124-Typed Enum Pins.md`.
macro_rules! convert_to_body {
    ($graph:ident, $producer:ident, $from:ident, $to:ident, Enum) => {
        return Err(inconvertible_target($to))
    };
    ($graph:ident, $producer:ident, $from:ident, $to:ident, $variant:ident) => {{
        let mut convert = IrnConvertTo::<dtype::$variant>::new_from($from);
        convert.input.connect($producer)?;
        $graph.add_node(convert).into_output_pin()
    }};
}

macro_rules! define_convert_to {
    ($($variant:ident => $value:ty, $meta:ty;)*) => {
        /// Inserts an `IrnConvertTo` node converting `producer` to `to`, for a
        /// target type only known at runtime (e.g. a reflected UBO field) -
        /// reifies the `DataType` into the statically-typed node. Errs on a
        /// non-value target (there is no conversion *to* an `Image`, a
        /// `Shader`, ...) and on `Enum` (nothing converts to an enum).
        pub fn convert_to(
            graph: &mut IrnGraph,
            producer: impl IntoOutputPin,
            to: DataType,
        ) -> Result<OutputPin<TypedAtConstruction>> {
            let producer = producer.into_output_pin();
            let from = producer.data_type();
            Ok(match to {
                $(
                    DataType::$variant => convert_to_body!(graph, producer, from, to, $variant),
                )*
                DataType::Image
                | DataType::UniformBuffer
                | DataType::Buffer
                | DataType::MultiChannelBuffer
                | DataType::Shader
                | DataType::RenderPipeline
                | DataType::BindGroupLayout
                | DataType::BindGroup => {
                    return Err(inconvertible_target(to));
                }
            })
        }
    };
}
values::for_each_value_variant!(define_convert_to);

fn inconvertible_target(to: DataType) -> utils::Error {
    format!("cannot convert a value to {to:?}").into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use compiler_backend::ir::{UboFieldDesc, UboLayoutDesc};
    use utils::ImageSize;
    use values::prelude::{FloatValue, ImageSizeValue};

    fn layout(fields: Vec<(&str, DataType)>) -> UboLayoutDesc {
        UboLayoutDesc {
            size: 0,
            fields: fields
                .into_iter()
                .map(|(name, data_type)| UboFieldDesc {
                    name: name.to_owned(),
                    offset: 0,
                    data_type,
                })
                .collect(),
        }
    }

    /// A producer whose type matches the field is wired straight in - no Convert.
    #[test]
    fn matching_type_connects_directly() {
        let mut graph = IrnGraph::default();
        let producer = graph.add_node_constant(FloatValue(0.0)).into_output_pin();
        let node_count = graph.nodes.len();
        let mut ubo = IrnUniformBuffer::new(None, layout(vec![("a", DataType::Float)]));
        connect_uniforms(&mut graph, &mut ubo, vec![("a".to_owned(), producer)]).unwrap();
        assert_eq!(ubo.uniforms[0].from, Some(producer.address));
        assert_eq!(
            graph.nodes.len(),
            node_count,
            "no Convert should be inserted"
        );
    }

    #[test]
    fn convertible_type_inserts_a_convert() {
        let mut graph = IrnGraph::default();
        let producer = graph
            .add_node_constant(ImageSizeValue(ImageSize {
                width: 1,
                height: 1,
            }))
            .into_output_pin();
        let mut ubo = IrnUniformBuffer::new(None, layout(vec![("a", DataType::Vec2)]));
        connect_uniforms(&mut graph, &mut ubo, vec![("a".to_owned(), producer)]).unwrap();
        let from = ubo.uniforms[0].from.expect("field should be connected");
        assert_ne!(
            from, producer.address,
            "the field is fed by the inserted Convert"
        );
    }

    #[test]
    fn inconvertible_type_errors() {
        let mut graph = IrnGraph::default();
        let producer = graph.add_node_constant(FloatValue(0.0)).into_output_pin();
        let mut ubo = IrnUniformBuffer::new(None, layout(vec![("a", DataType::Image)]));
        assert!(connect_uniforms(&mut graph, &mut ubo, vec![("a".to_owned(), producer)]).is_err());
    }

    /// `convert_to` reifies a runtime `DataType` into the statically-typed
    /// `IrnConvertTo` node - same graph shape as spelling the type at compile
    /// time.
    #[test]
    fn convert_to_reifies_the_runtime_data_type() {
        let mut graph = IrnGraph::default();
        let producer = graph
            .add_node_constant(ImageSizeValue(ImageSize {
                width: 1,
                height: 1,
            }))
            .into_output_pin();
        let converted = convert_to(&mut graph, producer, DataType::Vec2).unwrap();
        assert_eq!(converted.data_type(), DataType::Vec2);
        assert_ne!(converted.address, producer.address);
    }

    #[test]
    fn convert_to_a_non_value_type_errors() {
        let mut graph = IrnGraph::default();
        let producer = graph.add_node_constant(FloatValue(0.0)).into_output_pin();
        assert!(convert_to(&mut graph, producer, DataType::Image).is_err());
    }
}
