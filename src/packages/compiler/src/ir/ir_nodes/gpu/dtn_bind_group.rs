use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, IntoOutputPin, TypedAtConstruction};
use runtime::operations::prelude::*;

/// Entries are name-only: each pin is named after the shader binding it fills,
/// and codegen resolves name -> binding number against the connected
/// DtnBindGroupLayout`'s named entries. See `115-Bind Groups and Layouts as IR Nodes.md`
/// and `110-Bind Groups from Shader Reflection.md`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnBindGroup {
    pub label: Option<String>,
    pub layout: InputPin<DtyBindGroupLayout>,
    /// Built via `add_entry` so the node owns each pin's name.
    pub(crate) entries: Vec<InputPin<TypedAtConstruction>>,
}

impl DtnBindGroup {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add an entry filling the shader binding named `binding_name`. The
    /// allowed producer types are `UniformBuffer` (a buffer binding), `Image`
    /// (a texture binding), and `Sampler` (a sampler binding).
    pub fn add_entry(&mut self, binding_name: impl Into<String>, producer: impl IntoOutputPin) {
        self.entries
            .push(InputPin::new_connected(binding_name, producer));
    }
}

impl_ir_node!(DtnBindGroup => BindGroup, BindGroup);
