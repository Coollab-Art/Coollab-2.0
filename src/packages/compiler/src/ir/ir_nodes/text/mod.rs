//! Nodes producing text. `DtnFloatToText` is filed here rather than with the
//! value nodes it reads, because it carries a float's *text* formatting options
//! and exists only to feed a template - it mirrors `runtime`'s `operations/text`
//! folder one-for-one. See `159-Text Snapshot Tests.md` for why the formatting
//! lives on the conversion node rather than in the template's placeholders.
//!
//! The text *rendering* pipeline also lives here:
//! `DtnLoadFont -> (DtnPlainTextToRichText | DtnMarkdownToRichText) ->
//! [DtnAnimateText*] -> DtnShapeText -> DtnGenerateGlyphAtlas -> DtnRenderText`.

mod dtn_animate_text_fall;
mod dtn_animate_text_rotate;
mod dtn_animate_text_scale;
mod dtn_extract_glyph_atlas_image;
mod dtn_float_to_text;
mod dtn_generate_glyph_atlas;
mod dtn_load_font;
mod dtn_markdown_to_rich_text;
mod dtn_plain_text_to_rich_text;
mod dtn_render_text;
mod dtn_shape_text;
mod dtn_text_template;

pub use dtn_animate_text_fall::*;
pub use dtn_animate_text_rotate::*;
pub use dtn_animate_text_scale::*;
pub use dtn_extract_glyph_atlas_image::*;
pub use dtn_float_to_text::*;
pub use dtn_generate_glyph_atlas::*;
pub use dtn_load_font::*;
pub use dtn_markdown_to_rich_text::*;
pub use dtn_plain_text_to_rich_text::*;
pub use dtn_render_text::*;
pub use dtn_shape_text::*;
pub use dtn_text_template::*;
