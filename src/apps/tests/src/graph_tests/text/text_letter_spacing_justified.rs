//! Letter spacing (0.1 em) combined with justified alignment - both spacings
//! (inter-letter and the justify stretch) must compose.

use crate::Result;
use compiler::data_graph::*;
use compiler::ir::*;
use runtime::operations::prelude::TextAlign;
use values::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let font_system = {
        let mut font = DtnLoadFont::new();
        font.path.connect(graph.add_node(DtnConstant::new(PathValue::new(""))));
        graph.add_node(font)
    };

    // Shared by the font size, the letter spacing and the max width.
    let unit = graph.add_node(DtnConstant::new(StringValue("vh".to_owned())));

    let rich_text = {
        let mut rich_text = DtnPlainTextToRichText::new();
        rich_text.text.connect(graph.add_node(DtnConstant::new(StringValue(
            "This text has both a custom letter spacing and justified alignment.\nWhen text is justified, the spacing between words is stretched so that each line exactly fills the maximum width of the layout (800 pixels here). This gives the paragraph clean, straight edges on both the left and the right sides, just like in a printed newspaper or a book.".to_owned(),
        ))));
        rich_text
            .font_size
            .connect(graph.add_node(DtnConstant::new(FloatValue(5.0))));
        rich_text.font_unit.connect(unit);
        rich_text
            .color
            .connect(graph.add_node(DtnConstant::new(ColorValue::new(1., 1., 1., 1.))));
        graph.add_node(rich_text)
    };

    let render_size = graph.add_node(DtnRenderSize);

    let layout = {
        let mut shape = DtnShapeText::new();
        shape.font_system.connect(font_system);
        shape.text.connect(rich_text);
        shape
            .line_height_multiplier
            .connect(graph.add_node(DtnConstant::new(FloatValue(1.2))));
        shape
            .letter_spacing
            .connect(graph.add_node(DtnConstant::new(FloatValue(0.1))));
        shape.letter_spacing_unit.connect(unit);
        shape
            .alignment
            .connect(graph.add_node(DtnConstant::new(TextAlign::Justified)));
        shape
            .max_width
            .connect(graph.add_node(DtnConstant::new(FloatValue(800.0))));
        shape.max_width_unit.connect(unit);
        shape.render_size.connect(render_size);
        graph.add_node(shape)
    };

    let atlas = {
        let mut atlas = DtnGenerateGlyphAtlas::new();
        atlas.font_system.connect(font_system);
        atlas.layout.connect(layout);
        graph.add_node(atlas)
    };

    let text_image = {
        let mut render = DtnRenderText::new();
        render.layout.connect(layout);
        render.atlas.connect(atlas);
        render.render_size.connect(render_size);
        graph.add_node(render)
    };

    graph.set_output(text_image);

    Ok(Box::new(graph))
}
