use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Debug/test tap: the raw atlas bitmap as an image.
// TODO(Text) Phase 2: delete this node and give `DtnGenerateGlyphAtlas` two
// outputs (image + glyph infos) instead.
#[derive(Debug, Clone, DataNode)]
pub struct DtnExtractGlyphAtlasImage {
    pub label: Option<String>,
    pub atlas: InputPin<DtyGlyphAtlas>,
}

impl DtnExtractGlyphAtlasImage {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnExtractGlyphAtlasImage => Image, ExtractGlyphAtlasImage);
