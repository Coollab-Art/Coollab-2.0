use crate::data_graph::DataNode;
use crate::ir::{BindGroupLayout, impl_ir_node};
use runtime::operations::prelude::*;

/// The layout shape is build-time config (the frontend reflects it from the shader's declared
/// globals - changing it means a different binding interface, i.e. a graph
/// recompile); the entries keep their shader-side names, which codegen
/// `DtnBindGroup` resolves against. The `@group(N)` index lives here rather than
/// on the pins that reference it (see `135-Dtn Nodes and Compiler Phases.md`).
/// See `115-Bind Groups and Layouts as IR Nodes.md`.
#[derive(Debug, Clone, DataNode)]
pub struct DtnBindGroupLayout {
    pub label: Option<String>,
    /// The `@group(N)` index this layout occupies in the shader interface - the
    /// single home of the group index. Pipelines and render passes derive it at
    /// codegen by peeking through their connected layout pins.
    pub group: u32,
    pub layout: BindGroupLayout,
}

impl_ir_node!(DtnBindGroupLayout => BindGroupLayout, BindGroupLayout);
