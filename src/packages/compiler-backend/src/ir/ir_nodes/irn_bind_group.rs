use crate::ir::{
    InputPin, InputPinView, IrNodeView, IrOutputPin, OutputPin, TypedAtConstruction, impl_ir_node,
};
use runtime::operations::prelude::*;

/// Entries are name-only: each pin is named after the shader binding it fills,
/// and lowering resolves name -> binding number against the connected
/// IrnBindGroupLayout`'s named entries. See `115-Bind Groups and Layouts as IR Nodes.md`
/// and `110-Bind Groups from Shader Reflection.md`.
#[derive(Debug, Clone)]
pub struct IrnBindGroup {
    pub label: Option<String>,
    pub layout: InputPin<dtype::BindGroupLayout>,
    /// The allowed producer types are `UniformBuffer` (a buffer binding),
    /// `Image` (a texture binding), and `Enum` (a sampler binding, its config an
    /// `InterpolationFilter` value).
    /// Build entries with `InputPin::new_connected(binding_name, producer)`.
    pub entries: Vec<InputPin<TypedAtConstruction>>,
}

impl IrnBindGroup {
    /// The entry pins are passed in already wired (see
    /// `89-Operation Pin Constructors.md`); the `layout` pin is wired here.
    pub fn new(
        label: Option<String>,
        layout: impl Into<OutputPin<dtype::BindGroupLayout>>,
        entries: Vec<InputPin<TypedAtConstruction>>,
    ) -> Self {
        let mut layout_pin = InputPin::new("layout");
        layout_pin.connect(layout.into());
        Self {
            label,
            layout: layout_pin,
            entries,
        }
    }
}

impl IrNodeView for IrnBindGroup {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![&self.layout];
        pins.extend(self.entries.iter().map(|entry| entry as &dyn InputPinView));
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> = vec![&mut self.layout];
        pins.extend(
            self.entries
                .iter_mut()
                .map(|entry| entry as &mut dyn InputPinView),
        );
        pins
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(IrnBindGroup => BindGroup, BindGroup);
