//! A continuous paragraph without explicit newlines: the 600px max width makes
//! cosmic-text break lines at word boundaries.

use crate::Result;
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
            "This is a single continuous paragraph without explicit newlines. When max_width is set to 600 pixels, cosmic-text automatically breaks lines at word boundaries so that no single line overflows the bounding box.".to_owned(),
        ))));
        text.font_path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(""))));
        text.font_size
            .connect(graph.add_node(DtnConstant::new(NumberValue(5.0))));
        text.color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(1., 1., 1., 1.))));
        text.line_height_multiplier
            .connect(graph.add_node(DtnConstant::new(NumberValue(1.2))));
        text.letter_spacing
            .connect(graph.add_node(DtnConstant::new(NumberValue(0.0))));
        text.alignment
            .connect(graph.add_node(DtnConstant::new(TextAlign::Left)));
        text.max_width
            .connect(graph.add_node(DtnConstant::new(NumberValue(600.0))));
        text.unit
            .connect(graph.add_node(DtnConstant::new(FontUnit::Vh)));
        text.render_size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(text)
    };

    graph.set_output(text);

    Ok(Box::new(graph))
}
