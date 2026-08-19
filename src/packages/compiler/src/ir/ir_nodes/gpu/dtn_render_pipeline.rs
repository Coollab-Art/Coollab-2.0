use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::{ConnectInto, InputPin, connected_pin};
use runtime::operations::prelude::*;
use runtime::operations::wgpu;

#[derive(Debug, Clone)]
pub struct BindGroupLayoutSlot {
    pub group_index: u32,
    pub layout: InputPin<DtyBindGroupLayout>,
}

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
    /// Order-independent; each layout carries the `@group(N)` it occupies, and
    /// codegen rebuilds the positional array wgpu wants from it. An empty group
    /// simply has no entry.
    #[data_node(pin_in = "layout")]
    pub(crate) bind_group_layouts: Vec<BindGroupLayoutSlot>,
    /// Index N is the slot the Nth vertex buffer the render pass binds must match.
    /// See `146-Vertex Buffer Layout as Config.md`.
    pub vertex_buffer_layouts: Vec<VertexBufferLayoutDesc>,
}

impl DtnRenderPipeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// Link a bind-group layout at `@group(N)` (pin named `bind_group_layout_N`
    /// after it). Order-independent; an empty group simply has no entry.
    /// Codegen errors on two layouts at one group.
    pub fn add_bind_group_layout<P: ConnectInto<DtyBindGroupLayout>>(
        &mut self,
        group_index: u32,
        producer: P,
    ) -> P::Output {
        let (pin, result) = connected_pin(format!("bind_group_layout_{group_index}"), producer);
        self.bind_group_layouts.push(BindGroupLayoutSlot {
            group_index,
            layout: pin,
        });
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
