use slots::InheritedRole;
use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;

/// Shapes a `RichText` into positioned glyphs (via cosmic-text), one span per
/// `RichChar`. The per-character `translation`/`scale`/`rotation` are ignored
/// here and carried through to be applied at draw time.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpShapeText)]
pub struct DtnShapeText {
    pub label: Option<String>,
    pub font_system: InputPin<DtyFontSystem>,
    pub text: InputPin<DtyRichText>,
    pub line_height_multiplier: InputPin<DtyNumber>,
    pub letter_spacing: InputPin<DtyNumber>,
    pub letter_spacing_unit: InputPin<DtyFontUnit>,
    pub alignment: InputPin<DtyTextAlign>,
    /// Maximum line width. Values <= 0 mean unbounded (no wrapping, alignment
    /// has no visible effect).
    pub max_width: InputPin<DtyNumber>,
    pub max_width_unit: InputPin<DtyFontUnit>,
    /// What the `Vh` units are relative to: feed it the render size
    /// (`DataGraph::render_size`).
    #[data_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
}

impl DtnShapeText {
    pub fn new() -> Self {
        Self::default()
    }
}

impl_ir_node!(boxed DtnShapeText => DtyTextLayout, ShapeText);
