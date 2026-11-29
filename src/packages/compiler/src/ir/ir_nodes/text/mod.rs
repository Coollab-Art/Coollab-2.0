//! HirNodes producing text. `HirFloatToText` is filed here rather than with the
//! value HirNodes it reads, because it carries a float's *text* formatting options
//! and exists only to feed a template - it mirrors `runtime`'s `operations/text`
//! folder one-for-one. See `159-Text Snapshot Tests.md` for why the formatting
//! lives on the conversion HirNode rather than in the template's placeholders.
//!
//! The text *rendering* pipeline also lives here:
//! `HirLoadFile -> HirMatchOption(HirParseFont | HirDefaultFont) -> (HirPlainTextToRichText | HirMarkdownToRichText) ->
//! [HirAnimateText*] -> HirShapeText -> HirGenerateGlyphAtlas -> HirTextMesher`,
//! whose geometry the `HirRenderText` composite (in `compiler::text`) draws.

mod hir_animate_text_fall;
mod hir_animate_text_rotate;
mod hir_animate_text_scale;
mod hir_default_font;
mod hir_float_to_text;
mod hir_generate_glyph_atlas;
mod hir_markdown_to_rich_text;
mod hir_parse_font;
mod hir_parse_string;
mod hir_plain_text_to_rich_text;
mod hir_shape_text;
mod hir_text_mesher;
mod hir_text_template;

pub use hir_animate_text_fall::*;
pub use hir_animate_text_rotate::*;
pub use hir_animate_text_scale::*;
pub use hir_default_font::*;
pub use hir_float_to_text::*;
pub use hir_generate_glyph_atlas::*;
pub use hir_markdown_to_rich_text::*;
pub use hir_parse_font::*;
pub use hir_parse_string::*;
pub use hir_plain_text_to_rich_text::*;
pub use hir_shape_text::*;
pub use hir_text_mesher::*;
pub use hir_text_template::*;
