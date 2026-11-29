use crate::hir_graph::HirNode;
use crate::ir::impl_ir_node;
use runtime::operations::prelude::*;

/// Vertex data baked into the graph, plus how many elements it holds: floats,
/// each attribute already in the encoding the pass reading it declares
/// (`HirMeshPass::declare_vertex_attribute`), since a vertex fetch converts
/// nothing. The count
/// is a required argument rather than a field with a default because it cannot
/// be derived here - it takes the shader's declared attribute widths, which only
/// the pass composite that reflected them knows - and a wrong one draws the
/// wrong geometry silently.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
#[hir_node(op = OpVertexBuffer)]
pub struct HirVertexBuffer {
    pub label: Option<String>,
    pub data: Vec<f32>,
    pub element_count: u32,
}

impl HirVertexBuffer {
    pub fn new(data: Vec<f32>, element_count: u32) -> Self {
        Self {
            label: None,
            data,
            element_count,
        }
    }
}

impl_ir_node!(HirVertexBuffer => DtyVertexBuffer, VertexBuffer);
