//! Operations producing text. `OpFloatToText` is filed here rather than with the
//! value operations it reads: a value-to-text conversion exists only to feed a
//! template, and it carries that type's *text* formatting options, so it belongs
//! beside the text it produces (see `131-IrNode and Operation Folders.md` for the
//! file-by-what-it-operates-on rule this bends, and `159-Text Snapshot Tests.md`
//! for why).
//!
//! The text *rendering* pipeline also lives here:
//! `OpLoadFile -> OpMatchOption(OpParseFont | OpDefaultFont) -> (OpPlainTextToRichText | OpMarkdownToRichText) ->
//! [OpAnimateText*] -> OpShapeText -> OpGenerateGlyphAtlas -> OpTextMesher`, whose
//! geometry the `DtnRenderText` composite's mesh pass then draws.

mod easing;
mod font_unit_pin;
mod op_animate_text_fall;
mod op_animate_text_rotate;
mod op_animate_text_scale;
mod op_default_font;
mod op_float_to_text;
mod op_generate_glyph_atlas;
mod op_markdown_to_rich_text;
mod op_parse_font;
mod op_parse_string;
mod op_plain_text_to_rich_text;
mod op_shape_text;
mod op_text_mesher;
mod op_text_template;
mod rich_text_style;
mod template;

pub use font_unit_pin::*;
pub use op_animate_text_fall::*;
pub use op_animate_text_rotate::*;
pub use op_animate_text_scale::*;
pub use op_default_font::*;
pub use op_float_to_text::*;
pub use op_generate_glyph_atlas::*;
pub use op_markdown_to_rich_text::*;
pub use op_parse_font::*;
pub use op_parse_string::*;
pub use op_plain_text_to_rich_text::*;
pub use op_shape_text::*;
pub use op_text_mesher::*;
pub use op_text_template::*;
pub use rich_text_style::*;
pub use template::*;
