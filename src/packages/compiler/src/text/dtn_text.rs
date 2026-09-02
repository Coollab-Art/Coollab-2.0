use crate::data_graph::{DataNode, TypedDataNode};
use crate::ir::{
    DtnGenerateGlyphAtlas, DtnParseFont, DtnMarkdownToRichText, DtnPlainTextToRichText,
    DtnShapeText, DtnLoadFile, IrGraph,
};
use crate::pin::{InputPin, OutputPin, OutputPinSpec};
use crate::text::DtnRenderText;
use runtime::operations::prelude::{
    DataType, DtyColor, DtyFloat, DtyFontUnit, DtyImage, DtyImageSize, DtyPath, DtyString,
    DtyTextAlign,
};
use utils::Result;
use values::prelude::{ColorMetadata, ColorValue, FloatMetadata, ValueMetadata};

/// Which markup the `text` pin is written in. Config rather than a pin: it picks
/// which conversion node the graph contains, so changing it restructures the
/// graph rather than changing a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextMarkup {
    Plain,
    Markdown,
}

/// Text as an image, in one node: loads the font, converts the string to rich
/// text, shapes it, rasterizes the glyphs it needs and draws them.
///
/// This is the whole pipeline for the common case. A graph that animates
/// individual characters composes the atomics itself instead, inserting a
/// `DtnAnimateText*` between the conversion and `DtnShapeText` - which is why
/// there is no either/or `rich_text` pin here - see
/// `164-Text Rendering as IR Nodes.md`.
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnText {
    pub label: Option<String>,
    markup: TextMarkup,
    pub text: InputPin<DtyString>,
    /// A font file to load. Empty falls back to the system fonts.
    pub font_path: InputPin<DtyPath>,
    pub font_size: InputPin<DtyFloat>,
    pub color: InputPin<DtyColor>,
    pub line_height_multiplier: InputPin<DtyFloat>,
    pub letter_spacing: InputPin<DtyFloat>,
    pub alignment: InputPin<DtyTextAlign>,
    /// 0 means unbounded - the text never wraps.
    pub max_width: InputPin<DtyFloat>,
    /// The unit `font_size`, `letter_spacing` and `max_width` are all measured in.
    pub unit: InputPin<DtyFontUnit>,
    pub render_size: InputPin<DtyImageSize>,
}

impl DtnText {
    pub fn new(markup: TextMarkup) -> Self {
        let mut node = dtn_text_with_pins!({
            label: None,
            markup,
        });
        node.font_size.metadata = Some(ValueMetadata::Float(FloatMetadata {
            default: 5.0,
            ..Default::default()
        }));
        node.line_height_multiplier.metadata = Some(ValueMetadata::Float(FloatMetadata {
            default: 1.2,
            ..Default::default()
        }));
        node.color.metadata = Some(ValueMetadata::Color(ColorMetadata {
            default: ColorValue::new(1., 1., 1., 1.),
            ..Default::default()
        }));
        node
    }

    // Feeds `DataNode::output_pin_specs`, which `#[derive(DataNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::Image)]
    }
}

impl TypedDataNode for DtnText {
    type Outputs = Result<OutputPin<DtyImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyImage>> {
        let render_size = self.render_size.require_producer()?;
        let unit = self.unit.require_producer()?;

        let font_system = {
            let mut file = DtnLoadFile::new();
            // TODO(DtnText) hot reload toggle for fonts?
            file.is_hot_reloaded = false;
            file.path.connect(self.font_path.require_producer()?);
            let file_node = graph.add_node(file);
            
            let mut font = DtnParseFont::new();
            font.data.connect(file_node);
            graph.add_node(font)
        };

        let rich_text = match self.markup {
            TextMarkup::Plain => {
                let mut convert = DtnPlainTextToRichText::new();
                convert.text.connect(self.text.require_producer()?);
                convert
                    .font_size
                    .connect(self.font_size.require_producer()?);
                convert.font_unit.connect(unit);
                convert.color.connect(self.color.require_producer()?);
                graph.add_node(convert)
            }
            TextMarkup::Markdown => {
                let mut convert = DtnMarkdownToRichText::new();
                convert.text.connect(self.text.require_producer()?);
                convert
                    .font_size
                    .connect(self.font_size.require_producer()?);
                convert.font_unit.connect(unit);
                convert.color.connect(self.color.require_producer()?);
                graph.add_node(convert)
            }
        };

        let layout = {
            let mut shape = DtnShapeText::new();
            shape.font_system.connect(font_system);
            shape.text.connect(rich_text);
            shape
                .line_height_multiplier
                .connect(self.line_height_multiplier.require_producer()?);
            shape
                .letter_spacing
                .connect(self.letter_spacing.require_producer()?);
            shape.letter_spacing_unit.connect(unit);
            shape.alignment.connect(self.alignment.require_producer()?);
            shape.max_width.connect(self.max_width.require_producer()?);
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

        let mut render = DtnRenderText::new();
        render.label = self.label;
        render.layout.connect(layout);
        render.glyph_info.connect(atlas.glyph_info);
        render.atlas.connect(atlas.image);
        render.render_size.connect(render_size);
        graph.add_node(render)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{DtnConstant, DtnRenderSize, codegen};
    use runtime::operations::prelude::TextAlign;
    use values::prelude::{FloatValue, FontUnit, PathValue, StringValue};

    fn wired(markup: TextMarkup, graph: &mut IrGraph) -> DtnText {
        let mut text = DtnText::new(markup);
        text.text
            .connect(graph.add_node(DtnConstant::new(StringValue("hi".to_owned()))));
        text.font_path
            .connect(graph.add_node(DtnConstant::new(PathValue::new(""))));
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
        text
    }

    /// Both markups expand into a graph that codegens - so the whole chain, from
    /// font load to the drawn image, is wired consistently.
    #[test]
    fn a_wired_text_node_codegens() {
        for markup in [TextMarkup::Plain, TextMarkup::Markdown] {
            let mut graph = IrGraph::new();
            let text = wired(markup, &mut graph);
            let image = graph.add_node(text).unwrap();
            graph.set_output(image);
            assert!(codegen(&graph).is_ok(), "{markup:?} failed to codegen");
        }
    }

    /// Every pin is required, so a forgotten one is a build error rather than an
    /// empty image.
    #[test]
    fn an_unwired_pin_errs() {
        assert!(
            IrGraph::new()
                .add_node(DtnText::new(TextMarkup::Plain))
                .is_err()
        );
    }

    /// A variable plugged into one of these starts at its metadata default, so
    /// these three carry a usable value rather than their type's zero.
    #[test]
    fn the_pins_whose_type_default_would_render_nothing_carry_a_real_one() {
        let text = DtnText::new(TextMarkup::Plain);
        for pin in [&text.font_size, &text.line_height_multiplier] {
            let Some(ValueMetadata::Float(metadata)) = &pin.metadata else {
                panic!("{} has no float metadata", pin.name);
            };
            assert!(metadata.default > 0.0, "{} defaults to 0", pin.name);
        }
    }
}
