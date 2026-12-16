//! Per-character spin-in animation: each letter of "Spinning!" rotates into place
//! (staggered by 0.1s per character), starting a full 360deg turn out. Snapshotted at several
//! frames to cover the animation's start, middle and settled end.

use crate::Result;
use crate::graph_tests::text::default_font;

use compiler::hir_graph::*;
use compiler::ir::*;
use compiler::text::HirRenderText;
use runtime::operations::prelude::TextAlign;
use slots::prelude::*;

pub fn test() -> Result<Box<dyn ErasedHirNode>> {
    let mut graph = HirGraph::new();

    let font_system = default_font(&mut graph);

    // Shared by the font size, the letter spacing and the max width.
    let unit = graph.add_node(HirConstant::new(FontUnit::Vh));

    let rich_text = {
        let mut rich_text = HirPlainTextToRichText::new();
        rich_text
            .text
            .connect(graph.add_node(HirConstant::new(TextValue("Spinning!".to_owned()))));
        rich_text
            .font_size
            .connect(graph.add_node(HirConstant::new(NumberValue(5.0))));
        rich_text.font_unit.connect(unit);
        rich_text
            .color
            .connect(graph.add_node(HirConstant::new(ColorValue::WHITE)));
        graph.add_node(rich_text)
    };

    let animated_text = {
        let mut animate = HirAnimateTextRotate::new();
        animate.text.connect(rich_text);
        animate
            .duration
            .connect(graph.add_node(HirConstant::new(DurationValue::from_seconds_f64(1.0))));
        animate
            .delay_per_char
            .connect(graph.add_node(HirConstant::new(DurationValue::from_seconds_f64(0.1))));
        animate
            .rotation_distance
            .connect(graph.add_node(HirConstant::new(NumberValue(360.0))));
        graph.add_node(animate)
    };

    let layout = {
        let mut shape = HirShapeText::new();
        shape.font_system.connect(font_system);
        shape.text.connect(animated_text);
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

    let text_image = {
        let mut render = HirRenderText::new();
        render.layout.connect(layout);
        render.glyph_info.connect(atlas.glyph_info);
        render.atlas.connect(atlas.image);
        graph.add_node(render)
    };

    graph.set_output(text_image);
    Ok(Box::new(graph))
}
