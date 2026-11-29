//! The whole ASCII range plus emoji, shaped and rendered with the default font
//! (Roboto, which has no emoji: `text_emoji` covers colour glyphs).
//! The base test the other text tests vary one setting of.

use crate::Result;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::text::{HirText, TextMarkup};
use runtime::operations::prelude::TextAlign;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let text = {
        let mut text = HirText::new(TextMarkup::Plain);
        text.text.connect(graph.add_node(HirConstant::new(TextValue(
            "abcdefghijklmnopqrstuvwxyz\nABCDEFGHIJKLMNOPQRSTUVWXYZ\n1234567890\n !@#$%^&*()_+-=[]{};':\",./<>?|😶‍🌫️💸⚙️".to_owned(),
        ))));
        text.font_path
            .connect(graph.add_node(HirConstant::new(PathValue::new(""))));
        text.font_size
            .connect(graph.add_node(HirConstant::new(NumberValue(5.0))));
        text.color
            .connect(graph.add_node(HirConstant::new(ColorValue::new(1., 1., 1., 1.))));
        text.line_height_multiplier
            .connect(graph.add_node(HirConstant::new(NumberValue(1.2))));
        text.letter_spacing
            .connect(graph.add_node(HirConstant::new(NumberValue(0.0))));
        text.alignment
            .connect(graph.add_node(HirConstant::new(TextAlign::Left)));
        text.max_width
            .connect(graph.add_node(HirConstant::new(NumberValue(0.0))));
        text.unit
            .connect(graph.add_node(HirConstant::new(FontUnit::Vh)));
        graph.add_node(text)
    };

    graph.set_output(text);

    Ok(Box::new(graph))
}
