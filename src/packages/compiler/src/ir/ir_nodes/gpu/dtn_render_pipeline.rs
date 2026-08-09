use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{ConnectInto, InputPin, connected_pin};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

/// Links a vertex + fragment shader module into a render pipeline, against the
/// bind-group layouts arriving through pins - the same `DtnBindGroupLayout`
/// nodes the bind groups are built from, so the layout is shared by identity.
/// Outputs a `RenderPipeline`.
/// See `101-MakeShader and MakeRenderPipeline Nodes.md`.
#[derive(Debug, Clone, DataNode)]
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
    /// Index N is the slot the Nth vertex buffer the render pass binds must match.
    /// See `146-Vertex Buffer Layout as Config.md`.
    pub vertex_buffer_layouts: Vec<VertexBufferLayoutDesc>,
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

impl_ir_node!(boxed DtnRenderPipeline => RenderPipeline, RenderPipeline);
