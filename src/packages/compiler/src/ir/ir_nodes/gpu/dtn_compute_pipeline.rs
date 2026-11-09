use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::ir::ir_nodes::gpu::BindGroupLayoutSlot;
use crate::pin::{ConnectInto, InputPin, connected_pin};
use runtime::operations::prelude::*;

/// Links a compute shader module into a compute pipeline, against the bind-group
/// layouts arriving through pins. Outputs a `ComputePipeline`, which carries
/// those layouts on to the compute pass building its bind groups. The render
/// twin is `DtnRenderPipeline`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnComputePipeline {
    pub label: Option<String>,
    pub compute_shader: InputPin<DtyShader>,
    /// Order-independent; each layout carries the `@group(N)` it occupies, and
    /// codegen rebuilds the positional array wgpu wants from it. An empty group
    /// simply has no entry.
    #[data_node(pin_in = "layout")]
    pub(crate) bind_group_layouts: Vec<BindGroupLayoutSlot>,
}

impl DtnComputePipeline {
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

impl_ir_node!(boxed DtnComputePipeline => DtyComputePipeline, ComputePipeline);
