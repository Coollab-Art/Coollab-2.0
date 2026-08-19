use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Draws a shaped text (one textured quad per glyph, sampled from the atlas)
/// centered in a canvas of `render_size`, applying each glyph's
/// translation/scale/rotation about its own center.
// TODO(Text) Phase 2: make this a composite expanding into the generic GPU
// atomics (`DtnRenderPipeline`, `DtnRenderPass`, dynamic vertex/index buffers)
// instead of an atomic whose op hand-builds its wgpu resources.
#[derive(Debug, Clone, DataNode)]
pub struct DtnRenderText {
    pub label: Option<String>,
    pub layout: InputPin<DtyTextLayout>,
    pub atlas: InputPin<DtyGlyphAtlas>,
    /// The canvas size the text is centered in. Feed it `DtnRenderSize`.
    pub render_size: InputPin<DtyImageSize>,
}

impl DtnRenderText {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(DtnRenderText => Image, RenderText);
