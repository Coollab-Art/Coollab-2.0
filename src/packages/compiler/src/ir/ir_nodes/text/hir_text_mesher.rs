use crate::hir_graph::{HirNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;
use slots::{Encoding, InheritedRole};

/// Turns a shaped text and its atlas placement into drawable geometry: one quad
/// per glyph, centered in `render_size`, with each glyph's translation, scale and
/// rotation baked into the vertex positions, and each glyph's colour written
/// in `color_encoding`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
#[hir_node(op = OpTextMesher)]
pub struct HirTextMesher {
    pub label: Option<String>,
    pub layout: InputPin<DtyTextLayout>,
    pub glyph_info: InputPin<DtyGlyphInfoMap>,
    /// The canvas to center the text in: feed it the render size
    /// (`HirGraph::render_size`).
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
    /// What the vertex shader drawing the geometry reads a glyph's colour as
    /// (`HirMeshPass::declare_vertex_attribute`). Required: a vertex fetch
    /// converts nothing, so another encoding draws wrong colours silently.
    pub color_encoding: Encoding,
}

impl HirTextMesher {
    pub fn new(color_encoding: Encoding) -> Self {
        hir_text_mesher_with_pins!({
            label: None,
            color_encoding,
        })
    }
}

/// Both buffers always exist (empty text simply yields empty ones) and each
/// carries its own element count, so a pass drawing them needs no separate
/// count. The interleaving behind `vertex_buffer` is documented on `OpTextMesher`
/// and matched by the attribute names `HirRenderText` states.
#[derive(StaticOutputs)]
pub struct TextMesherOutputs {
    pub vertex_buffer: OutputPin<DtyVertexBuffer>,
    pub index_buffer: OutputPin<DtyIndexBuffer>,
}

impl_ir_node!(boxed HirTextMesher => outputs TextMesherOutputs, TextMesher);
