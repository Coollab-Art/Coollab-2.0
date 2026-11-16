//! Graph tests for the text nodes. A graph whose output pin is a String is
//! snapshotted as a `.txt` and compared exactly - see `guidelines/testing.md`.
//!
//! `float_to_text_*` and `text_template` each exercise one node alone - the two
//! `float_to_text_*` being one `FloatTextFormat` each; `formatted_message` is the
//! real-life arrangement they combine into.
//!
//! The `text*` tests exercise the text *rendering* pipeline (font loading,
//! rich-text conversion, shaping, glyph atlas, rendering, per-character
//! animation), each varying one setting of the base `text` test.

use crate::graph_tests;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::pin::OutputPin;
use compiler::text::DtnLoadFont;
use runtime::operations::prelude::DtyFontSystem;
use values::prelude::*;

graph_tests!(
    float_to_text_decimals,
    float_to_text_shortest,
    formatted_message,
    text,
    text_align_center,
    text_align_justified,
    text_align_justified_font,
    text_align_right,
    text_animation,
    text_animation_combined,
    text_animation_rotate,
    text_atlas,
    text_empty,
    text_emoji,
    text_default_font,
    text_letter_spacing,
    text_letter_spacing_justified,
    text_letter_spacing_negative,
    text_line_height_double,
    text_line_height_tight,
    text_markdown,
    text_markdown_font,
    text_template,
    text_word_overflow,
    text_word_wrap,
);

/// A font committed under `test-fonts/`, so the references are the same on
/// every machine.
fn test_font(file_name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("test-fonts")
        .join(file_name)
}

/// The font a text node uses when no font file is picked.
fn default_font(graph: &mut DataGraph) -> OutputPin<DtyFontSystem> {
    let mut font = DtnLoadFont::new();
    font.path
        .connect(graph.add_node(DtnConstant::new(PathValue::new(""))));
    graph.add_node(font)
}
