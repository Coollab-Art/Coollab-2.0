use crate::ir::{
    connected_pin, impl_ir_node, ConnectInto, InputPin, InputPinView, IrNodeView, IrOutputPin,
};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Links a vertex + fragment shader module into a render pipeline, against the
/// bind-group layouts arriving through pins - the same `IrnBindGroupLayout`
/// nodes the bind groups are built from, so the layout is shared by identity.
/// Outputs a `RenderPipeline`.
/// See `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone)]
pub struct IrnRenderPipeline {
    pub label: Option<String>,
    pub color_targets: Vec<wgpu::ColorTargetState>,
    pub depth_format: Option<wgpu::TextureFormat>,
    pub vertex_shader: InputPin<DtyShader>,
    pub fragment_shader: InputPin<DtyShader>,
    /// Each layout paired with the `@group(N)` index it is linked at.
    /// Order-independent. An empty group simply has no entry. Lowering rebuilds
    /// the positional array wgpu wants. See `130-Node Construction API.md`.
    pub(crate) bind_group_layouts: Vec<(u32, InputPin<DtyBindGroupLayout>)>,
    /// Built via `add_vertex_buffer_layout` so the node owns each pin's name
    /// (see the "node owns its pins' metadata" rule in `1-ir-architecture.md`).
    pub(crate) vertex_buffer_layouts: Vec<InputPin<DtyVertexBufferLayout>>,
}

impl Default for IrnRenderPipeline {
    fn default() -> Self {
        Self {
            label: None,
            color_targets: Vec::new(),
            depth_format: None,
            vertex_shader: InputPin::new("vertex_shader"),
            fragment_shader: InputPin::new("fragment_shader"),
            bind_group_layouts: Vec::new(),
            vertex_buffer_layouts: Vec::new(),
        }
    }
}

impl IrnRenderPipeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// Link a bind-group layout at its `@group(N)` index. Order-independent;
    /// an empty group simply has no entry.
    pub fn add_bind_group_layout<P: ConnectInto<DtyBindGroupLayout>>(
        &mut self,
        group_index: u32,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(format!("bind_group_layout_{group_index}"), producer);
        self.bind_group_layouts.push((group_index, pin));
        result
    }

    /// Add a vertex-buffer layout (auto-named `vertex_buffer_layout_N`; the
    /// position is the `@location` base the buffer binds at). Same return
    /// convention as `InputPin::connect`.
    pub fn add_vertex_buffer_layout<P: ConnectInto<DtyVertexBufferLayout>>(
        &mut self,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(
            format!("vertex_buffer_layout_{}", self.vertex_buffer_layouts.len()),
            producer,
        );
        self.vertex_buffer_layouts.push(pin);
        result
    }
}

impl IrNodeView for IrnRenderPipeline {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![&self.vertex_shader, &self.fragment_shader];
        pins.extend(
            self.bind_group_layouts
                .iter()
                .map(|(_, pin)| pin as &dyn InputPinView),
        );
        pins.extend(
            self.vertex_buffer_layouts
                .iter()
                .map(|pin| pin as &dyn InputPinView),
        );
        pins
    }
    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        let mut pins: Vec<&mut dyn InputPinView> =
            vec![&mut self.vertex_shader, &mut self.fragment_shader];
        pins.extend(
            self.bind_group_layouts
                .iter_mut()
                .map(|(_, pin)| pin as &mut dyn InputPinView),
        );
        pins.extend(
            self.vertex_buffer_layouts
                .iter_mut()
                .map(|pin| pin as &mut dyn InputPinView),
        );
        pins
    }
    fn output_pins(&self) -> Vec<IrOutputPin> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(boxed IrnRenderPipeline => RenderPipeline, RenderPipeline);
