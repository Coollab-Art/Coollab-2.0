use crate::ir::{
    DataNode, InputPin, InputPinView, OutputPinSpec, TypedAtConstruction, impl_ir_node,
};
use runtime::operations::prelude::*;

/// IR form of an ISF render-size expression: the raw `WIDTH`/`HEIGHT` strings plus
/// the pins feeding the values they reference. Turned by codegen into a `RenderSizeDesc`.
/// The payload of `DtnRenderSizeExpression` (its only consumer; see
/// `100-Render Pass Output Size Pin.md`).
// A pin-bearing payload rather than a node, so it enumerates its own pins for its
// owner to forward to.
#[derive(Debug, Clone, Default)]
pub struct IrRenderSize {
    pub width: Option<String>,
    pub height: Option<String>,
    /// Feeds `$WIDTH`/`$HEIGHT`; `Some` iff an expression references them, or a
    /// dimension is `None` (None = use the render size for that dimension).
    pub render_size: Option<InputPin<DtyImageSize>>,
    /// One pin per `$name` referenced in an expression, each **named after that
    /// `$name`** - codegen reads the name off the pin.
    pub named_inputs: Vec<InputPin<TypedAtConstruction>>,
}

impl IrRenderSize {
    pub fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = Vec::new();
        if let Some(render_size) = &self.render_size {
            pins.push(render_size);
        }
        pins.extend(self.named_inputs.iter().map(|pin| pin as &dyn InputPinView));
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
                .map(|pin| pin as &mut dyn InputPinView),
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

// The only node with a hand-written `DataNode` impl: its pins live inside the
// `IrRenderSize` payload, which `#[derive(DataNode)]`'s field scan cannot see
// through. Goes away with the payload, once a generic small-CPU-math-op node
// subsumes this one.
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
    fn output_pin_specs(&self) -> Vec<OutputPinSpec> {
        self.output_pin_specs_impl()
    }
}

impl_ir_node!(DtnRenderSizeExpression => ImageSize, RenderSizeExpression);
