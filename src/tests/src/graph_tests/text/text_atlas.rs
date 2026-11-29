//! Snapshots the glyph atlas bitmap itself (not the rendered text): every
//! distinct glyph rasterized once, shelf-packed with 1px padding.

use crate::Result;
use crate::graph_tests::text::default_font;
use compiler::hir_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::TextAlign;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let font_system = default_font(&mut graph);

    // Shared by the font size, the letter spacing and the max width.
    let unit = graph.add_node(HirConstant::new(FontUnit::Vh));

    let rich_text = {
        let mut rich_text = HirPlainTextToRichText::new();
        rich_text.text.connect(graph.add_node(HirConstant::new(TextValue(
            "abcdefghijklmnopqrstuvwxyz\nABCDEFGHIJKLMNOPQRSTUVWXYZ\n1234567890\n !@#$%^&*()_+-=[]{};':\",./<>?|😶‍🌫️💸⚙️".to_owned(),
        ))));
        rich_text
            .font_size
            .connect(graph.add_node(HirConstant::new(NumberValue(5.0))));
        rich_text.font_unit.connect(unit);
        rich_text
            .color
            .connect(graph.add_node(HirConstant::new(ColorValue::new(1., 1., 1., 1.))));
        graph.add_node(rich_text)
    };


    let layout = {
        let mut shape = HirShapeText::new();
        shape.font_system.connect(font_system);
        shape.text.connect(rich_text);
        shape
            .line_height_multiplier
            .connect(graph.add_node(HirConstant::new(NumberValue(1.2))));
        shape
            .letter_spacing
            .connect(graph.add_node(HirConstant::new(NumberValue(0.0))));
        shape.letter_spacing_unit.connect(unit);
        shape
            .alignment
            .connect(graph.add_node(HirConstant::new(TextAlign::Left)));
        shape
            .max_width
            .connect(graph.add_node(HirConstant::new(NumberValue(0.0))));
        shape.max_width_unit.connect(unit);
        graph.add_node(shape)
    };

    let atlas = {
        let mut atlas = HirGenerateGlyphAtlas::new();
        atlas.font_system.connect(font_system);
        atlas.layout.connect(layout);
        graph.add_node(atlas)
    };

    graph.set_output(atlas.image);

    Ok(Box::new(graph))
}
