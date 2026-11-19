//! The text-rendering composites: everything between a shaped layout and an
//! image. `DtnRenderText` draws already-shaped text, and `DtnText` is the whole
//! pipeline in one DataNode for the common case. Its atomics live in
//! `ir/ir_nodes/text/`, mirroring `runtime`'s `operations/text/`.

mod dtn_load_font;
mod dtn_text;
mod render_text;

pub use dtn_load_font::DtnLoadFont;
pub use dtn_text::{DtnText, TextMarkup};
pub use render_text::DtnRenderText;
