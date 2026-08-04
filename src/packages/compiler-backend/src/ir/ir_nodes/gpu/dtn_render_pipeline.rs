use crate::ir::{
    ConnectInto, InputPin, InputPinView, DataNode, OutputPinSpec, connected_pin, impl_ir_node,
};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Links a vertex + fragment shader module into a render pipeline, against the
/// bind-group layouts arriving through pins - the same `DtnBindGroupLayout`
/// nodes the bind groups are built from, so the layout is shared by identity.
/// Outputs a `RenderPipeline`.
/// See `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone)]
pub struct DtnRenderPipeline {
    pub label: Option<String>,
    pub primitive: wgpu::PrimitiveState,
    pub color_targets: Vec<wgpu::ColorTargetState>,
    pub depth_stencil_state: Option<wgpu::DepthStencilState>,
    pub vertex_shader: InputPin<DtyShader>,
    pub fragment_shader: InputPin<DtyShader>,
    /// Order-independent; each layout's `@group(N)` index lives on the
    /// connected `DtnBindGroupLayout` node, and codegen rebuilds the positional
    /// array wgpu wants from it. An empty group simply has no entry.
    /// See `130-Node Construction API.md`.
    pub(crate) bind_group_layouts: Vec<InputPin<DtyBindGroupLayout>>,
    /// Built via `add_vertex_buffer_layout` so the node owns each pin's name
    /// (see the "node owns its pins' metadata" rule in `guidelines/ir-architecture.md`).
    pub(crate) vertex_buffer_layouts: Vec<InputPin<DtyVertexBufferLayout>>,
}

impl Default for DtnRenderPipeline {
    fn default() -> Self {
        Self {
            label: None,
            primitive: wgpu::PrimitiveState::default(),
            color_targets: Vec::new(),
            depth_stencil_state: None,
            vertex_shader: InputPin::new("vertex_shader"),
            fragment_shader: InputPin::new("fragment_shader"),
            bind_group_layouts: Vec::new(),
            vertex_buffer_layouts: Vec::new(),
        }
    }
}

impl DtnRenderPipeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// Link a bind-group layout (auto-named `bind_group_layout_N`). Its
    /// `@group(N)` index comes from the connected `DtnBindGroupLayout` node.
    /// Order-independent; an empty group simply has no entry.
    pub fn add_bind_group_layout<P: ConnectInto<DtyBindGroupLayout>>(
        &mut self,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(
            format!("bind_group_layout_{}", self.bind_group_layouts.len()),
            producer,
        );
        self.bind_group_layouts.push(pin);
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

/// Returns a `wgpu::DepthStencilState` initialized with standard 3D rendering defaults
/// (depth write enabled, compare Less, default stencil/bias).
pub fn default_depth_stencil_state(format: wgpu::TextureFormat) -> wgpu::DepthStencilState {
    wgpu::DepthStencilState {
        format,
        depth_write_enabled: Some(true),
        depth_compare: Some(wgpu::CompareFunction::Less),
        stencil: wgpu::StencilState::default(),
        bias: wgpu::DepthBiasState::default(),
    }
}

impl DataNode for DtnRenderPipeline {
    fn label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        let mut pins: Vec<&dyn InputPinView> = vec![&self.vertex_shader, &self.fragment_shader];
        pins.extend(
            self.bind_group_layouts
                .iter()
                .map(|pin| pin as &dyn InputPinView),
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
                .map(|pin| pin as &mut dyn InputPinView),
        );
        pins.extend(
            self.vertex_buffer_layouts
                .iter_mut()
                .map(|pin| pin as &mut dyn InputPinView),
        );
        pins
    }
    fn output_pins(&self) -> Vec<OutputPinSpec> {
        Self::output_pins_impl()
    }
}
impl_ir_node!(boxed DtnRenderPipeline => RenderPipeline, RenderPipeline);
