use crate::gpu_helpers::{
    HirConstantSampler, HirInitialColorAttachment, HirMeshPass, NO_ANISOTROPY, TextureReads,
};
use crate::hir_graph::{HirNode, TypedHirNode};
use crate::ir::{HirConstant, HirTextMesher, IrGraph};
use crate::pin::{InputPin, InputPinGroup, OutputPin, OutputPinSpec};
use runtime::operations::prelude::{
    DataType, DtyColorImage, DtyGlyphInfoMap, DtyImageSize, DtyTextLayout, MipmapMode,
    SamplerAddressModes, SamplerFilter,
};
use runtime::operations::wgpu;
use slots::InheritedRole;
use slots::prelude::ColorValue;
use slots::{AcceptedEncodings, AlphaEncoding, ColorRange, Encoding, Format, Stored, Transfer};
use utils::Result;

/// Linear and premultiplied, so glyphs blend as light does, edges included.
/// In range, as a glyph's colour is. In [`COLOR_FORMAT`].
const COLOR_ENCODING: Encoding = Encoding::Color {
    transfer: Transfer::Linear,
    alpha: AlphaEncoding::Premultiplied,
    range: ColorRange::InRange,
};

/// What the text is drawn into stores [`COLOR_ENCODING`] in: 16-bit floats,
/// which keep linear light's darks.
const COLOR_FORMAT: Format = Format::F16;

/// A glyph's colour, as the vertex shader reads it, and the mesher writes it:
/// linear, so the fragment tints in linear light. Clamped into [0, 1], which
/// the image it is drawn into holds: a text colour typed past 1 is clipped.
// TODO(Color) keep it, in an image declared overshooting, without warning
// every 8-bit reader of a text in range.
const VERTEX_COLOR_ENCODING: Encoding = Encoding::Color {
    transfer: Transfer::Linear,
    alpha: AlphaEncoding::Straight,
    range: ColorRange::InRange,
};

/// Draws a shaped text into a transparent image of `render_size`: one atlas-sampled
/// quad per glyph, alpha-blended, with each glyph's translation, scale and
/// rotation already baked into the geometry by `HirTextMesher`.
///
/// Takes the atlas's two outputs separately because that is what its two
/// consumers want - the mesher reads the uv rects, the pass binds the bitmap.
/// See `164-Text Rendering as IR Nodes.md`.
#[derive(Debug, Clone, HirNode)]
pub struct HirRenderText {
    pub label: Option<String>,
    pub layout: InputPin<DtyTextLayout>,
    pub glyph_info: InputPin<DtyGlyphInfoMap>,
    /// The atlas bitmap, sampled per glyph.
    #[hir_node(encodings = AcceptedEncodings::only(COLOR_ENCODING))]
    pub atlas: InputPin<DtyColorImage>,
    #[hir_node(inherited_role = InheritedRole::render_size())]
    pub render_size: InputPin<DtyImageSize>,
}

impl HirRenderText {
    pub fn new() -> Self {
        Self::default()
    }

    // Feeds `HirNode::output_pin_specs`, which `#[derive(HirNode)]` generates.
    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::COLOR_IMAGE)]
    }
}

impl TypedHirNode for HirRenderText {
    type Outputs = Result<OutputPin<DtyColorImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyColorImage>> {
        let render_size = self.render_size.require_producer()?;

        let mut pass = HirMeshPass::new(
            include_str!("./vertex.wgsl"),
            include_str!("./fragment.wgsl"),
            // Filtered and tinted as light: the compiler converts it.
            TextureReads::ByName(vec![(
                "t_atlas".to_owned(),
                AcceptedEncodings::only(COLOR_ENCODING),
            )]),
        )?;
        pass.declare_vertex_attribute("color", VERTEX_COLOR_ENCODING)?;

        let geometry = {
            let mut mesher = HirTextMesher::new(VERTEX_COLOR_ENCODING);
            mesher.layout.connect(self.layout.require_producer()?);
            mesher
                .glyph_info
                .connect(self.glyph_info.require_producer()?);
            mesher.render_size.connect(render_size);
            graph.add_node(mesher)
        };

        let color_attachment = {
            let mut attachment =
                HirInitialColorAttachment::new(Stored::new(COLOR_ENCODING, COLOR_FORMAT)?)?;
            attachment.size.connect(render_size);
            // Transparent, so the text composites over whatever it is drawn onto.
            attachment
                .clear_color
                .connect(graph.add_node(HirConstant::new(ColorValue::TRANSPARENT)));
            graph.add_node(attachment)?
        };

        let pass = {
            pass.label = Some(self.label.unwrap_or_else(|| "Render Text".to_owned()));
            pass.add_color_target(
                "color",
                Stored::new(COLOR_ENCODING, COLOR_FORMAT)?,
                Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                color_attachment,
            )?;
            // The names, and their order, are what the reflection turns into this
            // buffer's layout - and what has to agree with `OpTextMesher`'s
            // interleaving, since a per-frame buffer states its own element count
            // and so has no float total for reflection to check. The unit test
            // below pins the layout the two share.
            pass.add_vertex_buffer(
                &["position", "uv", "color"],
                wgpu::VertexStepMode::Vertex,
                geometry.vertex_buffer,
            )?;
            pass.set_index_buffer(geometry.index_buffer);
            // `vertex_end` deliberately unconnected: the index buffer knows how
            // many indices it holds, so the pass draws all of them.
            pass.input_pin("t_atlas")?
                .connect(self.atlas.require_producer()?)?;
            pass.input_pin("s_atlas")?.connect(graph.add_node(
                // Linear, unmipped: the atlas is sampled roughly 1:1 and holds
                // tightly packed glyphs, so a mip chain would bleed neighbours in.
                HirConstantSampler::new(
                    SamplerFilter::Linear,
                    MipmapMode::Off,
                    NO_ANISOTROPY,
                    SamplerAddressModes::default(),
                ),
            ))?;
            graph.add_node(pass)?
        };
        pass.output_pin_named("color")?.try_typed::<DtyColorImage>()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader_interface::VertexAttributes;

    /// `OpTextMesher` writes `[position.xy, uv.xy, color.rgba]` per vertex, and
    /// nothing checks that against the shader at build time - a per-frame buffer
    /// states its own element count, so there is no float total to divide. This
    /// pins the layout the two agree on: 32 bytes per vertex, the three
    /// attributes at 0, 8 and 16.
    #[test]
    fn the_reflected_vertex_layout_matches_the_mesher_interleaving() {
        let module = naga::front::wgsl::parse_str(include_str!("./vertex.wgsl")).unwrap();
        let attributes = VertexAttributes::reflect(&module).unwrap();
        let indices = attributes.resolve(&["position", "uv", "color"]).unwrap();
        let layout = attributes
            .buffer_layout(&indices, wgpu::VertexStepMode::Vertex)
            .unwrap();

        assert_eq!(layout.array_stride, 32);
        assert_eq!(
            layout
                .attributes
                .iter()
                .map(|attribute| (attribute.offset, attribute.format))
                .collect::<Vec<_>>(),
            vec![
                (0, wgpu::VertexFormat::Float32x2),
                (8, wgpu::VertexFormat::Float32x2),
                (16, wgpu::VertexFormat::Float32x4),
            ]
        );
    }

    /// Every pin is required, so a forgotten connection is a build error rather
    /// than an empty render.
    #[test]
    fn an_unwired_pin_errs() {
        assert!(IrGraph::new().add_node(HirRenderText::new()).is_err());
    }
}
