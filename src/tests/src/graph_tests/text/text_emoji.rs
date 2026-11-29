//! Colour glyphs keep their colours: three saturated emoji (red, green, blue)
//! from a colour font, drawn white-tinted so the tint leaves them unchanged.
//! The atlas stores them in sRGB, unlike the coverage masks of plain glyphs,
//! for which white and alpha read the same in any colour space.

use crate::Result;
use crate::graph_tests::text::test_font;
use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::text::{HirText, TextMarkup};
use runtime::operations::prelude::TextAlign;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let text = {
        let mut text = HirText::new(TextMarkup::Plain);
        text.text
            .connect(graph.add_node(HirConstant::new(TextValue("🍓🌿💙".to_owned()))));
        text.font_path
            .connect(graph.add_node(HirConstant::new(PathValue::new(test_font(
                "NotoColorEmoji-Subset.ttf",
            )))));
        text.font_size
            .connect(graph.add_node(HirConstant::new(NumberValue(30.0))));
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
