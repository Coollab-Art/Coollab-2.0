use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{
    HirGenerateGlyphAtlas, HirMarkdownToRichText, HirPlainTextToRichText, HirShapeText, IrGraph,
};
use crate::pin::{InputPin, OutputPin, OutputPinSpec};
use crate::text::{HirLoadFont, HirRenderText};
use runtime::operations::prelude::{
    DataType, DtyColor, DtyColorImage, DtyFontUnit, DtyImageSize, DtyNumber, DtyPath, DtyText,
    DtyTextAlign,
};
use slots::InheritedRole;
use slots::prelude::{ColorValue, NumberValue, Value};
use utils::Result;

/// Which markup the `text` pin is written in. Config rather than a pin: it picks
/// which conversion HirNode the graph contains, so changing it restructures the
/// graph rather than changing a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextMarkup {
    Plain,
    Markdown,
}

/// Text as an image, in one HirNode: loads the font, converts the string to rich
/// text, shapes it, rasterizes the glyphs it needs and draws them.
///
/// This is the whole pipeline for the common case. A graph that animates
/// individual characters composes the atomics itself instead, inserting a
/// `HirAnimateText*` between the conversion and `HirShapeText` - which is why
/// there is no either/or `rich_text` pin here - see
/// `164-Text Rendering as IR Nodes.md`.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirText {
    pub label: Option<String>,
    markup: TextMarkup,
    pub text: InputPin<DtyText>,
    /// A font file to load. Empty uses the default font, the embedded Roboto.
    pub font_path: InputPin<DtyPath>,
    pub font_size: InputPin<DtyNumber>,
    #[hir_node(cpu_value_encodings)]
    pub color: InputPin<DtyColor>,
    pub line_height_multiplier: InputPin<DtyNumber>,
    pub letter_spacing: InputPin<DtyNumber>,
    pub alignment: InputPin<DtyTextAlign>,
    /// 0 means unbounded - the text never wraps.
    pub max_width: InputPin<DtyNumber>,
    /// The unit `font_size`, `letter_spacing` and `max_width` are all measured in.
    // TODO(Text) a text's lengths are in a font unit of its own, and in pixels, not in the scene
    // frame (`slots`'s `frame.rs`) every other length is in: to decide with the text plan.
    pub unit: InputPin<DtyFontUnit>,
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
}

impl HirText {
    pub fn new(markup: TextMarkup) -> Self {
        let mut node = hir_text_with_pins!({
            label: None,
            markup,
        });
        node.font_size.default = Some(Value::Number(NumberValue(5.0)));
        node.line_height_multiplier.default = Some(Value::Number(NumberValue(1.2)));
        node.color.default = Some(Value::Color(ColorValue::WHITE));
        node
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::COLOR_IMAGE)]
    }
}

impl TypedHirNode for HirText {
    type Outputs = Result<OutputPin<DtyColorImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyColorImage>> {
        let render_size = self.render_size.require_producer()?;
        let unit = self.unit.require_producer()?;

        let font_system = {
            let mut font = HirLoadFont::new();
            font.path.connect(self.font_path.require_producer()?);
            graph.add_node(font)?
        };

        let rich_text = match self.markup {
            TextMarkup::Plain => {
                let mut convert = HirPlainTextToRichText::new();
                convert.text.connect(self.text.require_producer()?);
                convert
                    .font_size
                    .connect(self.font_size.require_producer()?);
                convert.font_unit.connect(unit);
                convert.color.connect(self.color.require_producer()?);
                graph.add_node(convert)
            }
            TextMarkup::Markdown => {
                let mut convert = HirMarkdownToRichText::new();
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
            let mut shape = HirShapeText::new();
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
            let mut atlas = HirGenerateGlyphAtlas::new();
            atlas.font_system.connect(font_system);
            atlas.layout.connect(layout);
            graph.add_node(atlas)
        };

        let mut render = HirRenderText::new();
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
    use crate::ir::HirConstant;
    use crate::test_utils::codegen_blocking;
    use runtime::operations::prelude::TextAlign;
    use slots::prelude::{FontUnit, NumberValue, PathValue, TextValue};

    fn wired(markup: TextMarkup, graph: &mut IrGraph) -> HirText {
        let mut text = HirText::new(markup);
        text.text
            .connect(graph.add_node(HirConstant::new(TextValue("hi".to_owned()))));
        text.font_path
            .connect(graph.add_node(HirConstant::new(PathValue::new(""))));
        text.font_size
            .connect(graph.add_node(HirConstant::new(NumberValue(5.0))));
        text.color
            .connect(graph.add_node(HirConstant::new(ColorValue::WHITE)));
        text.line_height_multiplier
            .connect(graph.add_node(HirConstant::new(NumberValue(1.2))));
        text.letter_spacing
            .connect(graph.add_node(HirConstant::new(NumberValue(0.0))));
        text.alignment
            .connect(graph.add_node(HirConstant::new(TextAlign::Left)));
        text.max_width
            .connect(graph.add_node(HirConstant::new(NumberValue(0.0))));
        text.unit
            .connect(graph.add_node(HirConstant::new(FontUnit::Vh)));
        text.render_size.connect(graph.test_render_size_parameter());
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
            assert!(
                codegen_blocking(&graph).is_ok(),
                "{markup:?} failed to codegen"
            );
        }
    }

    /// Every pin is required, so a forgotten one is a build error rather than an
    /// empty image.
    #[test]
    fn an_unwired_pin_errs() {
        assert!(
            IrGraph::new()
                .add_node(HirText::new(TextMarkup::Plain))
                .is_err()
        );
    }

    /// A read of the value store plugged into one of these starts at its
    /// default, so these carry a usable value rather than their type's zero.
    #[test]
    fn the_pins_whose_type_default_would_render_nothing_carry_a_real_one() {
        let text = HirText::new(TextMarkup::Plain);
        for pin in [&text.font_size, &text.line_height_multiplier] {
            let Some(Value::Number(default)) = &pin.default else {
                panic!("{} has no number default", pin.name);
            };
            assert!(default.0 > 0.0, "{} defaults to 0", pin.name);
        }
    }
}
