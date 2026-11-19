//! DataNodes producing text. `DtnFloatToText` is filed here rather than with the
//! value DataNodes it reads, because it carries a float's *text* formatting options
//! and exists only to feed a template - it mirrors `runtime`'s `operations/text`
//! folder one-for-one. See `159-Text Snapshot Tests.md` for why the formatting
//! lives on the conversion DataNode rather than in the template's placeholders.
//!
//! The text *rendering* pipeline also lives here:
//! `DtnLoadFile -> DtnMatchOption(DtnParseFont | DtnDefaultFont) -> (DtnPlainTextToRichText | DtnMarkdownToRichText) ->
//! [DtnAnimateText*] -> DtnShapeText -> DtnGenerateGlyphAtlas -> DtnTextMesher`,
//! whose geometry the `DtnRenderText` composite (in `compiler::text`) draws.

mod dtn_animate_text_fall;
mod dtn_animate_text_rotate;
mod dtn_animate_text_scale;
mod dtn_default_font;
mod dtn_float_to_text;
mod dtn_generate_glyph_atlas;
mod dtn_markdown_to_rich_text;
mod dtn_parse_font;
mod dtn_parse_string;
mod dtn_plain_text_to_rich_text;
mod dtn_shape_text;
mod dtn_text_mesher;
mod dtn_text_template;

pub use dtn_animate_text_fall::*;
pub use dtn_animate_text_rotate::*;
pub use dtn_animate_text_scale::*;
pub use dtn_default_font::*;
pub use dtn_float_to_text::*;
pub use dtn_generate_glyph_atlas::*;
pub use dtn_markdown_to_rich_text::*;
pub use dtn_parse_font::*;
pub use dtn_parse_string::*;
pub use dtn_plain_text_to_rich_text::*;
pub use dtn_shape_text::*;
pub use dtn_text_mesher::*;
pub use dtn_text_template::*;
