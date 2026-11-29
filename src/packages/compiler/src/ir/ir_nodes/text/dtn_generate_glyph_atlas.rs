use crate::data_graph::{DataNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;
use slots::{Encoding, Produces};

/// Rasterizes the glyphs of a shaped text into a packed atlas bitmap. The atlas
/// accumulates across frames: a glyph is rasterized once and reused.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpGenerateGlyphAtlas)]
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

/// The bitmap and the uv rects are always both present and always come from the
/// same rasterization, so they are named fields rather than a producer set - and
/// sharing one `KeyedOutputs` is what keeps them from ever being a frame
/// apart. The image is an ordinary `Image`, so the render pass binds it like any
/// texture and any image DataNode can inspect it.
#[derive(StaticOutputs)]
pub struct GlyphAtlasOutputs {
    /// sRGB in 8 bits, its glyphs' coverage premultiplied.
    #[output(produces = Produces::Fixed(Encoding::SRGB_U8_PREMULTIPLIED))]
    pub image: OutputPin<DtyColorImage>,
    pub glyph_info: OutputPin<DtyGlyphInfoMap>,
}

impl_ir_node!(boxed DtnGenerateGlyphAtlas => outputs GlyphAtlasOutputs, GenerateGlyphAtlas);
