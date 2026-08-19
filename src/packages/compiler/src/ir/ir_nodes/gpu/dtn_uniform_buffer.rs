use crate::data_graph::DataNode;
use crate::ir::{UboLayout, impl_ir_node};
use crate::pin::{InputPin, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use utils::Result;

/// A UBO field name paired with the producer that feeds it. Collected while
/// building the shader source (before the block is reflected), then wired in by
/// `DtnUniformBuffer::connect_uniforms`.
pub type UniformProducers = Vec<(String, OutputPin<TypedAtConstruction>)>;

/// A single uniform buffer, which may be shared between several render passes.
/// Its fields are value pins derived from the reflected shader block (`new`),
/// each typed from the block's declared GLSL type and **named after the field it
/// fills**: codegen matches each pin to its `layout` field by name. Wire each
/// by name (`ubo.input_pin(NAME)?.connect(producer)`).
/// See `6-Uniform Buffer as RuntimeNode.md`,
/// `95-Uniform Buffer Pins and Backend Layout.md`,
/// `110-Bind Groups from Shader Reflection.md`, `118-UBO Field Type Checking.md`,
/// and `120-Convert Redesign.md`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnUniformBuffer {
    pub label: Option<String>,
    /// The shader block's std140 byte layout, reflected off the consuming
    /// shader at graph build (`reflect_ubo_layout`).
    pub layout: UboLayout,
    /// Dynamic-arity: one value pin per layout field, typed from the layout.
    // TODO(Compiler) should be `pub(crate)` like every other pin `Vec`, but
    // `DtnAllInOneFullscreenPass::expand_into` assigns this wholesale to transplant
    // already-connected pins built from the same reflected layout. Needs a
    // `set_uniforms(pins)` expressing that move first. See `136-DataNode Derive.md`.
    pub uniforms: Vec<InputPin<TypedAtConstruction>>,
}

impl DtnUniformBuffer {
    /// Derives one unconnected value pin per shader-block field, each typed from
    /// the *reflected layout* (not its future producer), so wiring type-checks
    /// against the shader's declared uniforms.
    pub fn new(layout: UboLayout) -> Self {
        let pins = layout
            .fields
            .iter()
            .map(|field| {
                InputPin::new_typed(field.name.clone(), field.shader_type.authoring_data_type())
            })
            .collect();
        Self {
            label: None,
            layout,
            uniforms: pins,
        }
    }

    /// Feeds each producer into the field pin of the same name. Errs when a name
    /// is unknown or the producer's type differs from the reflected field type -
    /// it never converts, because **whoever collects a producer inserts the
    /// explicit convert** (`convert_to_if_needed`, compiler-frontend), so a
    /// conversion is always a visible graph node rather than something a wiring
    /// loop slips in.
    pub fn connect_uniforms(&mut self, uniforms: UniformProducers) -> Result<()> {
        for (field_name, producer) in uniforms {
            self.input_pin(&field_name)?.connect(producer)?;
        }
        Ok(())
    }
}

impl_ir_node!(DtnUniformBuffer => UniformBuffer, UniformBuffer);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DtnConstant, IntoOutputPin, IrGraph, UboField};
    use values::prelude::FloatValue;

    fn layout(fields: Vec<(&str, ShaderType)>) -> UboLayout {
        UboLayout {
            size: 0,
            fields: fields
                .into_iter()
                .map(|(name, shader_type)| UboField {
                    name: name.to_owned(),
                    offset: 0,
                    shader_type,
                })
                .collect(),
        }
    }

    /// Field pins are typed from the reflected layout and wired by name like
    /// any other node's pins.
    #[test]
    fn field_pin_connects_by_name() {
        let mut graph = IrGraph::new();
        let producer = graph.add_node(DtnConstant::new(FloatValue(0.0)));
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", ShaderType::Float)]));
        let pin = ubo.input_pin("a").unwrap();
        assert_eq!(pin.data_type(), DataType::Float);
        pin.connect(producer).unwrap();
        assert_eq!(ubo.uniforms[0].from, Some(producer.address));
    }

    /// A shader's `uint` field is authored with the same signed `Int` as its
    /// `int` field - the many-to-one collapse that removed the `Uint` value.
    #[test]
    fn an_unsigned_field_is_authored_as_a_signed_int() {
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", ShaderType::Uint)]));
        assert_eq!(ubo.input_pin("a").unwrap().data_type(), DataType::Int);
    }

    /// A mismatched producer is rejected by the pin's connect-time type check:
    /// the UBO type-checks but never converts - inserting the convert is the
    /// collector's job (`convert_to_if_needed`).
    #[test]
    fn mismatched_type_is_rejected() {
        let mut graph = IrGraph::new();
        let producer = graph.add_node(DtnConstant::new(FloatValue(0.0)));
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", ShaderType::IVec2)]));
        assert!(ubo.input_pin("a").unwrap().connect(producer).is_err());
    }

    /// `connect_uniforms` is the bulk form of the same by-name wiring, and
    /// inherits the pin's type check rather than converting around it.
    #[test]
    fn connect_uniforms_wires_every_field_and_rejects_a_mismatch() {
        let mut graph = IrGraph::new();
        let float = graph.add_node(DtnConstant::new(FloatValue(0.0)));
        let mut ubo = DtnUniformBuffer::new(layout(vec![
            ("a", ShaderType::Float),
            ("b", ShaderType::Float),
        ]));
        ubo.connect_uniforms(vec![
            ("b".to_owned(), float.into_output_pin()),
            ("a".to_owned(), float.into_output_pin()),
        ])
        .unwrap();
        assert!(
            ubo.uniforms
                .iter()
                .all(|pin| pin.from == Some(float.address))
        );

        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", ShaderType::IVec2)]));
        assert!(
            ubo.connect_uniforms(vec![("a".to_owned(), float.into_output_pin())])
                .is_err()
        );
    }

    /// An unknown field name is rejected at lookup.
    #[test]
    fn unknown_field_is_rejected() {
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", ShaderType::Float)]));
        assert!(ubo.input_pin("missing").is_err());
    }
}
