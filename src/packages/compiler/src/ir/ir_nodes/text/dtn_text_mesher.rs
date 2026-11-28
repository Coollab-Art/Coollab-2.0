use crate::data_graph::{DataNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;
use slots::{Encoding, InheritedRole};

/// Turns a shaped text and its atlas placement into drawable geometry: one quad
/// per glyph, centered in `render_size`, with each glyph's translation, scale and
/// rotation baked into the vertex positions, and each glyph's colour written
/// in `color_encoding`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
#[data_node(op = OpTextMesher)]
pub struct DtnTextMesher {
    pub label: Option<String>,
    pub layout: InputPin<DtyTextLayout>,
    pub glyph_info: InputPin<DtyGlyphInfoMap>,
    /// The canvas to center the text in: feed it the render size
    /// (`DataGraph::render_size`).
    #[data_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
    /// What the vertex shader drawing the geometry reads a glyph's colour as
    /// (`DtnMeshPass::vertex_attribute_encoding`). Required: a vertex fetch
    /// converts nothing, so another encoding draws wrong colours silently.
    pub color_encoding: Encoding,
}

impl DtnTextMesher {
    pub fn new(color_encoding: Encoding) -> Self {
        dtn_text_mesher_with_pins!({
            label: None,
            color_encoding,
        })
    }
}

/// Both buffers always exist (empty text simply yields empty ones) and each
/// carries its own element count, so a pass drawing them needs no separate
/// count. The interleaving behind `vertex_buffer` is documented on `OpTextMesher`
/// and matched by the attribute names `DtnRenderText` states.
#[derive(StaticOutputs)]
pub struct TextMesherOutputs {
    pub vertex_buffer: OutputPin<DtyVertexBuffer>,
    pub index_buffer: OutputPin<DtyIndexBuffer>,
}

impl_ir_node!(boxed DtnTextMesher => outputs TextMesherOutputs, TextMesher);
