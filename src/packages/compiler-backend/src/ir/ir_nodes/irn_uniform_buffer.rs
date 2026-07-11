use crate::ir::{
    impl_ir_node, InputPin, InputPinView, IrNodeView, IrOutputPin, TypedAtConstruction,
    UboLayoutDesc,
};
use runtime::operations::prelude::*;

/// A single uniform buffer, which may be shared between several render passes.
/// Its fields are value pins derived from the reflected shader block (`new`),
/// each typed from the block's declared GLSL type and **named after the field it
/// fills**: lowering matches each pin to its `layout` field by name. Wire each
/// by name (`ubo.input_pin(NAME)?.connect(producer)`).
/// See `6-Uniform Buffer as Operation.md`,
/// `95-Uniform Buffer Pins and Backend Layout.md`,
/// `110-Bind Groups from Shader Reflection.md`, `118-UBO Field Type Checking.md`,
/// and `120-Convert Redesign.md`.
#[derive(Debug, Clone)]
pub struct IrnUniformBuffer {
    pub label: Option<String>,
    /// The shader block's std140 byte layout, reflected off the consuming
    /// shader at graph build (`reflect_ubo_layout`).
    pub layout: UboLayoutDesc,
    /// Dynamic-arity: one value pin per layout field, typed from the layout.
    pub uniforms: Vec<InputPin<TypedAtConstruction>>,
}

impl IrnUniformBuffer {
    /// Derives one unconnected value pin per shader-block field, each typed from
    /// the *reflected layout* (not its future producer), so wiring type-checks
    /// against the shader's declared uniforms.
    pub fn new(label: Option<String>, layout: UboLayoutDesc) -> Self {
        let pins = layout
            .fields
            .iter()
            .map(|field| InputPin::new_typed(field.name.clone(), field.data_type))
            .collect();
        Self {
            label,
            layout,
            uniforms: pins,
        }
    }
}

impl IrNodeView for IrnUniformBuffer {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.uniforms
            .iter()
            .map(|pin| pin as &dyn InputPinView)
            .collect()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.uniforms
            .iter_mut()
            .map(|pin| pin as &mut dyn InputPinView)
            .collect()
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnUniformBuffer => UniformBuffer, UniformBuffer);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{IrnGraph, UboFieldDesc};
    use values::prelude::FloatValue;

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

    /// Field pins are typed from the reflected layout and wired by name like
    /// any other node's pins.
    #[test]
    fn field_pin_connects_by_name() {
        let mut graph = IrnGraph::default();
        let producer = graph.add_node_constant(FloatValue(0.0)).output_pin();
        let mut ubo = IrnUniformBuffer::new(None, layout(vec![("a", DataType::Float)]));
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
        let mut graph = IrnGraph::default();
        let producer = graph.add_node_constant(FloatValue(0.0)).output_pin();
        let mut ubo = IrnUniformBuffer::new(None, layout(vec![("a", DataType::Image)]));
        assert!(ubo.input_pin("a").unwrap().connect(producer).is_err());
    }

    /// An unknown field name is rejected at lookup.
    #[test]
    fn unknown_field_is_rejected() {
        let mut ubo = IrnUniformBuffer::new(None, layout(vec![("a", DataType::Float)]));
        assert!(ubo.input_pin("missing").is_err());
    }
}
