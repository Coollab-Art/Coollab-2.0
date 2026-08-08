use crate::data_graph::DataNode;
use crate::ir::{UboLayout, impl_ir_node};
use crate::pin::{InputPin, TypedAtConstruction};
use runtime::operations::prelude::*;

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
    // `DtnFullscreenPass::expand_into` assigns this wholesale to transplant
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
            .map(|field| InputPin::new_typed(field.name.clone(), field.data_type))
            .collect();
        Self {
            label: None,
            layout,
            uniforms: pins,
        }
    }
}

impl_ir_node!(DtnUniformBuffer => UniformBuffer, UniformBuffer);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DtnConstant, IrGraph, UboField};
    use values::prelude::FloatValue;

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

    /// Field pins are typed from the reflected layout and wired by name like
    /// any other node's pins.
    #[test]
    fn field_pin_connects_by_name() {
        let mut graph = IrGraph::new();
        let producer = graph.add_node(DtnConstant::new(FloatValue(0.0)));
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", DataType::Float)]));
        let pin = ubo.input_pin("a").unwrap();
        assert_eq!(pin.data_type(), DataType::Float);
        pin.connect(producer).unwrap();
        assert_eq!(ubo.uniforms[0].from, Some(producer.address));
    }

    /// A mismatched producer is rejected by the pin's connect-time type check:
    /// the UBO type-checks but never converts - that's the frontend's job
    /// (`connect_uniforms`).
    #[test]
    fn mismatched_type_is_rejected() {
        let mut graph = IrGraph::new();
        let producer = graph.add_node(DtnConstant::new(FloatValue(0.0)));
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", DataType::Image)]));
        assert!(ubo.input_pin("a").unwrap().connect(producer).is_err());
    }

    /// An unknown field name is rejected at lookup.
    #[test]
    fn unknown_field_is_rejected() {
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", DataType::Float)]));
        assert!(ubo.input_pin("missing").is_err());
    }
}
