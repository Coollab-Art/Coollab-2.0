use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Rasterizes the glyphs of a shaped text into a packed atlas bitmap. The atlas
/// accumulates across frames: a glyph is rasterized once and reused.
#[derive(Debug, Clone, DataNode)]
pub struct DtnGenerateGlyphAtlas {
    pub label: Option<String>,
    pub font_system: InputPin<DtyFontSystem>,
    pub layout: InputPin<DtyTextLayout>,
}

impl DtnGenerateGlyphAtlas {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnGenerateGlyphAtlas => GlyphAtlas, GenerateGlyphAtlas);
