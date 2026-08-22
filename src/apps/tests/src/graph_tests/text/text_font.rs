//! The whole ASCII range rendered with a custom font file (glyphs the font
//! lacks - like the emoji - fall back to nothing, since the font system only
//! holds this one font).

use crate::Result;
use crate::graph_tests::boldonse_font;
use compiler::data_graph::*;
use compiler::ir::*;
use compiler::text::{DtnText, TextMarkup};
use runtime::operations::prelude::TextAlign;
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let text = {
        let mut text = DtnText::new(TextMarkup::Plain);
        text.text.connect(graph.add_node(DtnConstant::new(StringValue(
            "abcdefghijklmnopqrstuvwxyz\nABCDEFGHIJKLMNOPQRSTUVWXYZ\n1234567890\n !@#$%^&*()_+-=[]{};':\",./<>?|😶‍🌫️💸⚙️".to_owned(),
        ))));
        text.font_path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(boldonse_font()))));
        text.font_size
            .connect(graph.add_node(DtnConstant::new(FloatValue(5.0))));
        text.color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(1., 1., 1., 1.))));
        text.line_height_multiplier
            .connect(graph.add_node(DtnConstant::new(FloatValue(1.2))));
        text.letter_spacing
            .connect(graph.add_node(DtnConstant::new(FloatValue(0.0))));
        text.alignment
            .connect(graph.add_node(DtnConstant::new(TextAlign::Left)));
        text.max_width
            .connect(graph.add_node(DtnConstant::new(FloatValue(0.0))));
        text.unit
            .connect(graph.add_node(DtnConstant::new(FontUnit::Vh)));
        text.render_size.connect(graph.add_node(DtnRenderSize));
        graph.add_node(text)
    };

    graph.set_output(text);

    Ok(Box::new(graph))
}
