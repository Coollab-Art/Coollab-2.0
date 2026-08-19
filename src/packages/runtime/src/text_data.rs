//! The data types flowing through the text pipeline: a shaped layout
//! (`OpShapeText`), and a rasterized glyph atlas (`OpGenerateGlyphAtlas`).
//! The font itself flows as `Data::FontSystem` (a bare `cosmic_text` handle,
//! no wrapper needed).

use crate::image_data::ImageData;
use std::collections::HashMap;

/// A shaped text: every glyph's position plus the per-character styling and
/// animation properties carried over from the `RichChar` it came from.
#[derive(Clone, Debug)]
pub struct TextLayoutData {
    pub glyphs: Vec<TextGlyph>,
    /// Size of the laid-out text in pixels, `[width, height]`.
    pub size: [f32; 2],
}

#[derive(Clone, Debug)]
pub struct TextGlyph {
    pub physical_x: f32,
    pub physical_y: f32,
    /// The Y position of the top of this glyph's line (from `LayoutRun::line_y`).
    /// Stored separately from `physical_y` to avoid changing the `cache_key`
    /// (which encodes sub-pixel offsets derived from the y passed to `physical()`).
    pub line_y: f32,
    pub cache_key: cosmic_text::CacheKey,
    /// The color cosmic-text attached to this glyph's span, if any.
    pub color_opt: Option<cosmic_text::Color>,
    // Animation properties mapped from the source `RichChar`.
    pub translation: [f32; 2],
    pub scale: [f32; 2],
    pub rotation: f32,
    pub color: [f32; 4],
}

/// A rasterized glyph atlas: the atlas bitmap plus where each glyph landed in it.
#[derive(Clone, Debug)]
pub struct GlyphAtlasData {
    pub image: ImageData,
    pub glyph_infos: HashMap<cosmic_text::CacheKey, GlyphInfo>,
}

/// One glyph's placement in the atlas: its uv rect (`[u0, v0, u1, v1]`) plus the
/// rasterizer's placement offsets and pixel size.
#[derive(Clone, Debug)]
pub struct GlyphInfo {
    pub uv: [f32; 4],
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
}
