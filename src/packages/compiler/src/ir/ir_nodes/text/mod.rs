//! Nodes producing text. `DtnFloatToText` is filed here rather than with the
//! value nodes it reads, because it carries a float's *text* formatting options
//! and exists only to feed a template - it mirrors `runtime`'s `operations/text`
//! folder one-for-one. See `159-Text Snapshot Tests.md` for why the formatting
//! lives on the conversion node rather than in the template's placeholders.

mod dtn_float_to_text;
mod dtn_text_template;

pub use dtn_float_to_text::*;
pub use dtn_text_template::*;
