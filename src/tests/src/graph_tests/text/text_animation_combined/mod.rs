//! Per-character fall-in chained with spin-in: "Falling & Spinning!" both drops and rotates
//! into place, proving the animate nodes compose by accumulating into the same
//! RichChar fields. Snapshotted at several frames.

use crate::Result;

use compiler::data_graph::*;
use compiler::ir::*;
use compiler::text::DtnRenderText;
use runtime::operations::prelude::{DtyTime, TextAlign, TimeComponent, TimeUnit};
use values::prelude::*;
use variables::prelude::*;

pub fn test() -> Result<Box<dyn ErasedDataNode>> {
    let mut graph = DataGraph::new();

    let font_system = {
        let mut file = DtnLoadFile::new();
        file.path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(""))));
        file.is_hot_reloaded = false;
        let file_node = graph.add_node(file);
        let mut font = DtnParseFont::new();
        font.data.connect(file_node);
        graph.add_node(font)
    };

    // Shared by the font size, the letter spacing and the max width.
    let unit = graph.add_node(DtnConstant::new(FontUnit::Vh));

    let rich_text = {
        let mut rich_text = DtnPlainTextToRichText::new();
        rich_text
            .text
            .connect(graph.add_node(DtnConstant::new(StringValue(
                "Falling & Spinning!".to_owned(),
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

    let time = {
        let time = graph.add_node(DtnVariable::<DtyTime>::new(
            VariableId("time".to_owned()),
            NamedVariable {
                name: "time".to_owned(),
                value: ValueWithMetadata::Time(TimeValue::ZERO, TimeMetadata::default()),
            },
        ));
        let mut convert = DtnConvertTimeToFloat::new(TimeComponent::Time, TimeUnit::Seconds);
        convert.time.connect(time);
        graph.add_node(convert)
    };

    // Shared by both animate nodes.
    let duration = graph.add_node(DtnConstant::new(FloatValue(1.0)));
    let delay_per_char = graph.add_node(DtnConstant::new(FloatValue(0.1)));

    let falling_text = {
        let mut animate = DtnAnimateTextFall::new();
        animate.text.connect(rich_text);
        animate.time.connect(time);
        animate.duration.connect(duration);
        animate.delay_per_char.connect(delay_per_char);
        animate
            .fall_distance
            .connect(graph.add_node(DtnConstant::new(FloatValue(20.0))));
        graph.add_node(animate)
    };

    let animated_text = {
        let mut animate = DtnAnimateTextRotate::new();
        animate.text.connect(falling_text);
        animate.time.connect(time);
        animate.duration.connect(duration);
        animate.delay_per_char.connect(delay_per_char);
        animate
            .rotation_distance
            .connect(graph.add_node(DtnConstant::new(FloatValue(360.0))));
        graph.add_node(animate)
    };

    let render_size = graph.add_node(DtnRenderSize);

    let layout = {
        let mut shape = DtnShapeText::new();
        shape.font_system.connect(font_system);
        shape.text.connect(animated_text);
        shape
            .line_height_multiplier
            .connect(graph.add_node(DtnConstant::new(FloatValue(1.0))));
        shape
            .letter_spacing
            .connect(graph.add_node(DtnConstant::new(FloatValue(0.0))));
        shape.letter_spacing_unit.connect(unit);
        shape
            .alignment
            .connect(graph.add_node(DtnConstant::new(TextAlign::Left)));
        shape
            .max_width
            .connect(graph.add_node(DtnConstant::new(FloatValue(0.0))));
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
        render.glyph_info.connect(atlas.glyph_info);
        render.atlas.connect(atlas.image);
        render.render_size.connect(render_size);
        graph.add_node(render)
    };

    graph.set_output(text_image);
    Ok(Box::new(graph))
}
