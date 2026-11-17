//! Colour glyphs keep their colours: three saturated emoji (red, green, blue)
//! from a colour font, drawn white-tinted so the tint leaves them unchanged.
//! The atlas stores them in sRGB, unlike the coverage masks of plain glyphs,
//! for which white and alpha read the same in any colour space.

use crate::Result;
use crate::graph_tests::text::test_font;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::text::{DtnText, TextMarkup};
use runtime::operations::prelude::TextAlign;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let text = {
        let mut text = DtnText::new(TextMarkup::Plain);
        text.text
            .connect(graph.add_node(DtnConstant::new(TextValue("🍓🌿💙".to_owned()))));
        text.font_path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(test_font(
                "NotoColorEmoji-Subset.ttf",
            )))));
        text.font_size
            .connect(graph.add_node(DtnConstant::new(NumberValue(30.0))));
        text.color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(1., 1., 1., 1.))));
        text.line_height_multiplier
            .connect(graph.add_node(DtnConstant::new(NumberValue(1.2))));
        text.letter_spacing
            .connect(graph.add_node(DtnConstant::new(NumberValue(0.0))));
        text.alignment
            .connect(graph.add_node(DtnConstant::new(TextAlign::Left)));
        text.max_width
            .connect(graph.add_node(DtnConstant::new(NumberValue(0.0))));
        text.unit
            .connect(graph.add_node(DtnConstant::new(FontUnit::Vh)));
        text.render_size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(text)
    };

    graph.set_output(text);

    Ok(Box::new(graph))
}
