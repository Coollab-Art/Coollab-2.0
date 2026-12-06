use crate::hir_graph::{HirNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin};
use runtime::operations::prelude::*;
use slots::{ProducedEncoding, Stored};

/// Rasterizes the glyphs of a shaped text into a packed atlas bitmap. The atlas
/// accumulates across frames: a glyph is rasterized once and reused.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpGenerateGlyphAtlas)]
pub struct HirGenerateGlyphAtlas {
    pub label: Option<String>,
    pub font_system: InputPin<DtyFontSystem>,
    pub layout: InputPin<DtyTextLayout>,
}

impl HirGenerateGlyphAtlas {
    pub fn new() -> Self {
        Self::default()
    }
}

/// The bitmap and the uv rects are always both present and always come from the
/// same rasterization, so they are named fields rather than a producer set - and
/// sharing one `KeyedOutputs` is what keeps them from ever being a frame
/// apart. The image is an ordinary `Image`, so the render pass binds it like any
/// texture and any image HirNode can inspect it.
#[derive(StaticOutputs)]
pub struct GlyphAtlasOutputs {
    /// sRGB in 8 bits, its glyphs' coverage premultiplied.
    #[output(
        encoding = ProducedEncoding::Fixed(Stored::SRGB_U8_PREMULTIPLIED.encoding()),
        format = Stored::SRGB_U8_PREMULTIPLIED.format()
    )]
    pub image: OutputPin<DtyColorImage>,
    pub glyph_info: OutputPin<DtyGlyphInfoMap>,
}

impl_ir_node!(boxed HirGenerateGlyphAtlas => outputs GlyphAtlasOutputs, GenerateGlyphAtlas);
