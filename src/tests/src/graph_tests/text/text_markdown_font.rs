//! Inline Markdown rendered with a custom font file. The font ships no bold or
//! italic face, so cosmic-text synthesizes the styles.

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
        let mut text = DtnText::new(TextMarkup::Markdown);
        text.text.connect(graph.add_node(DtnConstant::new(TextValue(
            "This is a **custom font** test\n*With multiple lines*\nAnd ***markdown*** formatting!".to_owned(),
        ))));
        text.font_path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(test_font(
                "Boldonse-Regular.ttf",
            )))));
        text.font_size
            .connect(graph.add_node(DtnConstant::new(NumberValue(5.0))));
        text.color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(1., 1., 1., 1.))));
        text.line_height_multiplier
            .connect(graph.add_node(DtnConstant::new(NumberValue(1.2))));
        text.letter_spacing
            .connect(graph.add_node(DtnConstant::new(NumberValue(0.0))));
        text.alignment
            .connect(graph.add_node(DtnConstant::new(TextAlign::Center)));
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
