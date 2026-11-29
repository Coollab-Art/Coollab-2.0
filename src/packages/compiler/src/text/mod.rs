//! The text-rendering composites: everything between a shaped layout and an
//! image. `HirRenderText` draws already-shaped text, and `HirText` is the whole
//! pipeline in one HirNode for the common case. Its atomics live in
//! `ir/ir_nodes/text/`, mirroring `runtime`'s `operations/text/`.

mod hir_load_font;
mod hir_text;
mod render_text;

pub use hir_load_font::HirLoadFont;
pub use hir_text::{HirText, TextMarkup};
pub use render_text::HirRenderText;
