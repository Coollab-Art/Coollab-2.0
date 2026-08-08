//! Wires collected uniform producers into an `DtnUniformBuffer`, and reifies
//! the explicit `DtnConvertTo` nodes bridging logical producers (a `Bool`, an
//! `ImageSize`, ...) to the shader's representation types.

use crate::data_graph::DataNode;
use crate::ir::{DtnConvertTo, DtnUniformBuffer, IrGraph};
use crate::pin::{IntoOutputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use utils::Result;

/// A UBO field name paired with the producer that feeds it. Collected while
/// building the shader source (before the block is reflected); wired into the
/// `DtnUniformBuffer` afterwards via `connect_uniforms`. The producer must
/// already have the field's representation type - conversions are explicit
/// graph nodes inserted by whoever collects the producer (`producer_for_field`) -
/// see `135-Dtn Nodes and Compiler Phases.md` and `120-Convert Redesign.md`.
pub type UniformProducers = Vec<(String, OutputPin<TypedAtConstruction>)>;

/// Feeds each producer into the UBO field of the same name. Errs when a field
/// name is unknown or the producer's type differs from the reflected field type
/// (the collector was responsible for inserting the explicit convert).
pub fn connect_uniforms(ubo: &mut DtnUniformBuffer, uniforms: UniformProducers) -> Result<()> {
    for (field_name, producer) in uniforms {
        ubo.input_pin(&field_name)?.connect(producer)?;
    }
    Ok(())
}

/// The producer to record for a UBO field declared with `glsl_type`: `producer`
/// itself when its type already is the field's representation type, else an
/// inserted explicit `DtnConvertTo` (e.g. a `Color` producer feeding a `vec4`
/// field converts to `Vec4`).
pub fn producer_for_field(
    graph: &mut IrGraph,
    producer: impl IntoOutputPin,
    glsl_type: &str,
) -> Result<OutputPin<TypedAtConstruction>> {
    let producer = producer.into_output_pin();
    let field_type = data_type_of_glsl_type(glsl_type)?;
    if producer.data_type() == field_type {
        Ok(producer)
    } else {
        convert_to(graph, producer, field_type)
    }
}

/// The `DataType` a UBO field declared with this GLSL type reflects back as
/// (mirrors `reflect.rs`'s naga-type mapping).
fn data_type_of_glsl_type(glsl_type: &str) -> Result<DataType> {
    Ok(match glsl_type {
        "float" => DataType::Float,
        "int" => DataType::Int,
        "uint" => DataType::Uint,
        "vec2" => DataType::Vec2,
        "vec3" => DataType::Vec3,
        "vec4" => DataType::Vec4,
        "ivec2" => DataType::IVec2,
        "ivec3" => DataType::IVec3,
        "ivec4" => DataType::IVec4,
        "uvec2" => DataType::UVec2,
        "uvec3" => DataType::UVec3,
        "uvec4" => DataType::UVec4,
        "mat3" => DataType::Mat3,
        "mat4" => DataType::Mat4,
        other => return Err(format!("'{other}' is not a supported UBO field type").into()),
    })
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
                | DataType::UniformBuffer
                | DataType::Buffer
                | DataType::MultiChannelBuffer
                | DataType::Shader
                | DataType::RenderPipeline
                | DataType::BindGroupLayout
                | DataType::BindGroup
                | DataType::Sampler
                | DataType::IndexBuffer
                | DataType::VertexBuffer
                | DataType::VertexBufferLayout
                | DataType::ColorAttachment
                | DataType::DepthStencilAttachment => {
                    return Err(format!("cannot convert a value to {to:?}").into());
                }
            })
        }
    };
}
values::for_each_value_variant!(define_convert_to);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DtnConstant, UboField, UboLayout};
    use utils::ImageSize;
    use values::prelude::{FloatValue, ImageSizeValue};

    fn layout(fields: Vec<(&str, DataType)>) -> UboLayout {
        UboLayout {
            size: 0,
            fields: fields
                .into_iter()
                .map(|(name, data_type)| UboField {
                    name: name.to_owned(),
                    offset: 0,
                    data_type,
                })
                .collect(),
        }
    }

    /// A producer whose type matches the field is wired straight in.
    #[test]
    fn matching_type_connects_directly() {
        let mut graph = IrGraph::new();
        let producer = graph
            .add_node(DtnConstant::new(FloatValue(0.0)))
            .into_output_pin();
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", DataType::Float)]));
        connect_uniforms(&mut ubo, vec![("a".to_owned(), producer)]).unwrap();
        assert_eq!(ubo.uniforms[0].from, Some(producer.address));
    }

    /// `connect_uniforms` never converts - a mismatched producer means the
    /// collector forgot the explicit convert, and errors.
    #[test]
    fn mismatched_type_errors() {
        let mut graph = IrGraph::new();
        let producer = graph
            .add_node(DtnConstant::new(ImageSizeValue(ImageSize {
                width: 1,
                height: 1,
            })))
            .into_output_pin();
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", DataType::Vec2)]));
        assert!(connect_uniforms(&mut ubo, vec![("a".to_owned(), producer)]).is_err());
    }

    /// `producer_for_field` inserts the explicit convert a differently-typed
    /// producer needs, and passes a matching one through untouched.
    #[test]
    fn producer_for_field_converts_only_when_needed() {
        let mut graph = IrGraph::new();
        let size = graph
            .add_node(DtnConstant::new(ImageSizeValue(ImageSize {
                width: 1,
                height: 1,
            })))
            .into_output_pin();
        let converted = producer_for_field(&mut graph, size, "vec2").unwrap();
        assert_eq!(converted.data_type(), DataType::Vec2);
        assert_ne!(converted.address, size.address);

        let float = graph
            .add_node(DtnConstant::new(FloatValue(0.0)))
            .into_output_pin();
        let untouched = producer_for_field(&mut graph, float, "float").unwrap();
        assert_eq!(untouched.address, float.address);
    }

    /// `convert_to` reifies a runtime `DataType` into the statically-typed
    /// `DtnConvertTo` node - same graph shape as spelling the type at compile
    /// time.
    #[test]
    fn convert_to_reifies_the_runtime_data_type() {
        let mut graph = IrGraph::new();
        let producer = graph
            .add_node(DtnConstant::new(ImageSizeValue(ImageSize {
                width: 1,
                height: 1,
            })))
            .into_output_pin();
        let converted = convert_to(&mut graph, producer, DataType::Vec2).unwrap();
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
