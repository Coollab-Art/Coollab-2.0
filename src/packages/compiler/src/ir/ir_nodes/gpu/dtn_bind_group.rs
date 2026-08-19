use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, IntoOutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;

#[derive(Debug, Clone)]
pub struct BindGroupEntry {
    pub binding: u32,
    pub pin: InputPin<TypedAtConstruction>,
}

#[derive(Debug, Clone, DataNode)]
pub struct DtnBindGroup {
    pub label: Option<String>,
    pub layout: InputPin<DtyBindGroupLayout>,
    /// Built via `add_entry` so the node owns each pin's name.
    #[data_node(pin_in = "pin")]
    pub(crate) entries: Vec<BindGroupEntry>,
}

impl DtnBindGroup {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add an entry filling the shader binding at `binding`, with the pin named
    /// `binding_name` (display only). The allowed producer types are
    /// `UniformBuffer` (a buffer binding), `Image`/`Depth` (a texture binding),
    /// and `Sampler` (a sampler binding).
    pub fn add_entry(
        &mut self,
        binding: u32,
        binding_name: impl Into<String>,
        producer: impl IntoOutputPin,
    ) {
        self.entries.push(BindGroupEntry {
            binding,
            pin: InputPin::new_connected(binding_name, producer),
        });
    }
}

impl_ir_node!(DtnBindGroup => BindGroup, BindGroup);
