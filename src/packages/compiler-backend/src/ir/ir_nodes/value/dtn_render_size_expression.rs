use crate::ir::{
    InputPin, InputPinView, DataNode, OutputPinSpec, TypedAtConstruction, impl_ir_node,
};
use runtime::operations::prelude::*;

/// IR form of an ISF render-size expression: the raw `WIDTH`/`HEIGHT` strings plus
/// the pins feeding the values they reference. Turned by codegen into a `RenderSizeDesc`.
/// The payload of `DtnRenderSizeExpression` (its only consumer; see
/// `100-Render Pass Output Size Pin.md`).
#[derive(Debug, Clone, Default)]
pub struct IrRenderSize {
    pub width: Option<String>,
    pub height: Option<String>,
    /// Feeds `$WIDTH`/`$HEIGHT`; `Some` iff an expression references them, or a
    /// dimension is `None` (None = use the render size for that dimension).
    pub render_size: Option<InputPin<DtyImageSize>>,
    pub named_inputs: Vec<IrRenderSizeInput>,
}

/// A `$name` referenced in a render-size expression, with the pin feeding its value.
#[derive(Debug, Clone)]
pub struct IrRenderSizeInput {
    pub name_in_expression: String,
    pub pin: InputPin<TypedAtConstruction>,
}

impl IrRenderSize {
    pub fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = Vec::new();
        if let Some(render_size) = &self.render_size {
            pins.push(render_size);
        }
        pins.extend(
            self.named_inputs
                .iter()
                .map(|input| &input.pin as &dyn InputPinView),
        );
        pins
    }

    pub fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> = Vec::new();
        if let Some(render_size) = &mut self.render_size {
            pins.push(render_size);
        }
        pins.extend(
            self.named_inputs
                .iter_mut()
                .map(|input| &mut input.pin as &mut dyn InputPinView),
        );
        pins
    }
}

/// Evaluates an ISF render-size expression (`$WIDTH/2`, etc.) to an `ImageSize`
/// each frame. A pure operation (its inputs flow through pins), distinct from the
/// ambient `DtnRenderSize` source. Temporary: a generic small-CPU-math-op
/// mechanism will subsume it later. See `95-Uniform Buffer Pins and Backend Layout.md`.
#[derive(Debug, Clone)]
pub struct DtnRenderSizeExpression {
    pub label: Option<String>,
    pub render_size: IrRenderSize,
}

impl DataNode for DtnRenderSizeExpression {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.render_size.input_pins()
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.render_size.input_pins_mut()
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(DtnRenderSizeExpression => ImageSize, RenderSizeExpression);
