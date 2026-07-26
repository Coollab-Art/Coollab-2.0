use crate::ir::{
    impl_ir_node, InputPin, InputPinView, IntoOutputPin, IrNodeView, IrOutputPin,
    TypedAtConstruction,
};
use runtime::operations::prelude::*;

/// Entries are name-only: each pin is named after the shader binding it fills,
/// and lowering resolves name -> binding number against the connected
/// IrnBindGroupLayout`'s named entries. See `115-Bind Groups and Layouts as IR Nodes.md`
/// and `110-Bind Groups from Shader Reflection.md`.
#[derive(Debug, Clone)]
pub struct IrnBindGroup {
    pub label: Option<String>,
    pub layout: InputPin<DtyBindGroupLayout>,
    /// Built via `add_entry` so the node owns each pin's name.
    pub(crate) entries: Vec<InputPin<TypedAtConstruction>>,
}

impl Default for IrnBindGroup {
    fn default() -> Self {
        Self {
            label: None,
            layout: InputPin::new("layout"),
            entries: Vec::new(),
        }
    }
}

impl IrnBindGroup {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add an entry filling the shader binding named `binding_name`. The
    /// allowed producer types are `UniformBuffer` (a buffer binding), `Image`
    /// (a texture binding), and `Enum` (a sampler binding, its config an
    /// `InterpolationFilter` value).
    pub fn add_entry(&mut self, binding_name: impl Into<String>, producer: impl IntoOutputPin) {
        self.entries
            .push(InputPin::new_connected(binding_name, producer));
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
