use crate::data_graph::DataNode;
use crate::ir::{UboLayout, impl_ir_node};
use crate::pin::{InputPin, InputPinGroup, OutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;
use utils::{OptionExt, Result};

/// A UBO field name paired with the producer that feeds it. Collected while
/// building the shader source (before the block is reflected), then wired in by
/// `DtnUniformBuffer::connect_uniforms`.
pub type UniformProducers = Vec<(String, OutputPin<TypedAtConstruction>)>;

/// A single uniform buffer, which may be shared between several render passes.
/// Its fields are value pins derived from the reflected shader block (`new`),
/// each typed by the value its field takes (`UboField::value_kind`) and
/// **named after the field it fills**, in field order. Wire each by name
/// (`ubo.input_pin(NAME)?.connect(producer)`).
/// See `6-Uniform Buffer as RuntimeNode.md`,
/// `95-Uniform Buffer Pins and Backend Layout.md`,
/// `110-Bind Groups from Shader Reflection.md`, `118-UBO Field Type Checking.md`,
/// and `120-Convert Redesign.md`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnUniformBuffer {
    pub label: Option<String>,
    /// The shader block's std140 byte layout, reflected off the consuming
    /// shader at graph build (`reflect_ubo_layout`).
    pub(crate) layout: UboLayout,
    /// Dynamic-arity: one value pin per layout field, typed from the layout,
    /// in its order - codegen pairs them by position.
    pub(crate) uniforms: Vec<InputPin<TypedAtConstruction>>,
}

impl DtnUniformBuffer {
    /// Derives one unconnected value pin per shader-block field, each typed from
    /// the *layout* (not its future producer), so wiring type-checks against
    /// the shader's declared uniforms.
    pub fn new(layout: UboLayout) -> Self {
        let pins = layout
            .fields
            .iter()
            .map(|field| InputPin::new_typed(field.name.clone(), field.value_type()))
            .collect();
        Self {
            label: None,
            layout,
            uniforms: pins,
        }
    }

    /// Feeds each producer into the field pin of the same name. Errs when a name
    /// is unknown or the producer's type differs from the value the field
    /// takes - it never converts: a field declares the value it takes
    /// (`UboLayout::declare_field`), and one of another kind than it stores
    /// is converted by an IrNode `convert_uniform_fields` inserts, so a
    /// conversion is always visible in the graph rather than something a
    /// wiring loop slips in.
    pub fn connect_uniforms(&mut self, uniforms: UniformProducers) -> Result<()> {
        for (field_name, producer) in uniforms {
            self.input_pin(&field_name)?.connect(producer)?;
        }
        Ok(())
    }

    /// The index and producer of each field whose value is another kind
    /// than it stores (`UboField::value_kind`). `None` for an unplugged one,
    /// which codegen refuses.
    pub(crate) fn fields_to_convert(&self) -> Vec<(usize, Option<OutputPin<TypedAtConstruction>>)> {
        self.layout
            .fields
            .iter()
            .zip(&self.uniforms)
            .enumerate()
            .filter(|(_, (field, _))| field.value_kind != field.encoding.kind())
            .map(|(index, (_, pin))| (index, pin.producer()))
            .collect()
    }

    /// Feeds the field at `index` with `converted`, its value converted to
    /// the kind it stores, which it takes from now on.
    pub(crate) fn feed_converted(
        &mut self,
        index: usize,
        converted: OutputPin<TypedAtConstruction>,
    ) -> Result<()> {
        let field = self
            .layout
            .fields
            .get_mut(index)
            .internal_context("a uniform field out of its buffer")?;
        field.value_kind = field.encoding.kind();
        let mut pin = InputPin::new_typed(field.name.clone(), field.value_type());
        pin.connect(converted)?;
        let replaced = self
            .uniforms
            .get_mut(index)
            .internal_context("a uniform pin out of its buffer")?;
        *replaced = pin;
        Ok(())
    }
}

impl_ir_node!(DtnUniformBuffer => DtyUniformBuffer, UniformBuffer);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DtnConstant, IntoOutputPin, IrGraph, UboField};
    use slots::prelude::NumberValue;
    use slots::{Encoding, FloatWidth, IntWidth};

    fn layout(fields: Vec<(&str, Encoding)>) -> UboLayout {
        UboLayout {
            size: 0,
            fields: fields
                .into_iter()
                .map(|(name, encoding)| UboField {
                    name: name.to_owned(),
                    offset: 0,
                    value_kind: encoding.kind(),
                    encoding,
                    role: None,
                })
                .collect(),
        }
    }

    /// Field pins are typed from the reflected layout and wired by name like
    /// any other DataNode's pins.
    #[test]
    fn field_pin_connects_by_name() {
        let mut graph = IrGraph::new();
        let producer = graph.add_node(DtnConstant::new(NumberValue(0.0)));
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", Encoding::Number(FloatWidth::F32))]));
        let pin = ubo.input_pin("a").unwrap();
        assert_eq!(pin.data_type(), DataType::NUMBER);
        pin.connect(producer).unwrap();
        assert_eq!(ubo.uniforms[0].from, Some(producer.address));
    }

    /// A shader's `uint` field is authored with the same signed `Int` as its
    /// `int` field - the many-to-one collapse that removed the `Uint` value.
    #[test]
    fn an_unsigned_field_is_authored_as_a_signed_int() {
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", Encoding::Integer(IntWidth::U32))]));
        assert_eq!(ubo.input_pin("a").unwrap().data_type(), DataType::INTEGER);
    }

    /// A mismatched producer is rejected by the pin's connect-time type check:
    /// the UBO type-checks but never converts - a field declares the value it
    /// takes instead (`UboLayout::declare_field`).
    #[test]
    fn mismatched_type_is_rejected() {
        let mut graph = IrGraph::new();
        let producer = graph.add_node(DtnConstant::new(NumberValue(0.0)));
        let mut ubo =
            DtnUniformBuffer::new(layout(vec![("a", Encoding::IntVector2(IntWidth::I32))]));
        assert!(ubo.input_pin("a").unwrap().connect(producer).is_err());
    }

    /// `connect_uniforms` is the bulk form of the same by-name wiring, and
    /// inherits the pin's type check rather than converting around it.
    #[test]
    fn connect_uniforms_wires_every_field_and_rejects_a_mismatch() {
        let mut graph = IrGraph::new();
        let float = graph.add_node(DtnConstant::new(NumberValue(0.0)));
        let mut ubo = DtnUniformBuffer::new(layout(vec![
            ("a", Encoding::Number(FloatWidth::F32)),
            ("b", Encoding::Number(FloatWidth::F32)),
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

        let mut ubo =
            DtnUniformBuffer::new(layout(vec![("a", Encoding::IntVector2(IntWidth::I32))]));
        assert!(
            ubo.connect_uniforms(vec![("a".to_owned(), float.into_output_pin())])
                .is_err()
        );
    }

    /// An unknown field name is rejected at lookup.
    #[test]
    fn unknown_field_is_rejected() {
        let mut ubo = DtnUniformBuffer::new(layout(vec![("a", Encoding::Number(FloatWidth::F32))]));
        assert!(ubo.input_pin("missing").is_err());
    }
}
