//! Justified alignment with a custom font file rather than the default one.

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
        text.text.connect(graph.add_node(DtnConstant::new(TextValue(
            "This is a justified text block rendered with a custom font.\nWhen text is justified, the spacing between words is stretched so that each line exactly fills the maximum width of the layout (800 pixels here). This gives the paragraph clean, straight edges on both the left and the right sides, just like in a printed newspaper or a book.".to_owned(),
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
            .connect(graph.add_node(DtnConstant::new(TextAlign::Justified)));
        text.max_width
            .connect(graph.add_node(DtnConstant::new(NumberValue(800.0))));
        text.unit
            .connect(graph.add_node(DtnConstant::new(FontUnit::Vh)));
        text.render_size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(text)
    };

    graph.set_output(text);

    Ok(Box::new(graph))
}
