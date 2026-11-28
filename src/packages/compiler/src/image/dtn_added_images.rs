use crate::data_graph::*;
use crate::gpu_helpers::{DtnFullscreenPass, TextureReads};
use crate::ir::*;
use crate::pin::*;
use runtime::operations::prelude::{DataType, DtyColorImage};
use runtime::texture_format_of;
use slots::{Accepts, AlphaEncoding, ColorRange, ColorSpace, ColorStorage, Encoding, FloatWidth};
use utils::Result;

/// The light of `a` and `b` added, pixel by pixel, at `a`'s size (`b` clamped at its edge), in
/// linear light and floats ([`ADDED_LIGHT_ENCODING`]). Their alphas combine as coverage,
/// `a + b(1 - a)`: the same in either order, and never past 1.
// TODO(Particles) N images summed in one pass, rather than N-1 passes chained, once a scene
// draws with many renderers.
#[derive(Debug, Clone, DataNode)]
pub struct DtnAddedImages {
    pub label: Option<String>,
    #[data_node(accepts = Accepts::only(ADDED_LIGHT_ENCODING))]
    pub a: InputPin<DtyColorImage>,
    #[data_node(accepts = Accepts::only(ADDED_LIGHT_ENCODING))]
    pub b: InputPin<DtyColorImage>,
}

impl DtnAddedImages {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn output_pin_specs_impl(&self) -> Vec<OutputPinSpec> {
        vec![OutputPinSpec::new("image", DataType::COLOR_IMAGE)]
    }
}

/// What light added up is held in: linear, in floats, past 1 where it adds up, its alpha
/// premultiplied - the coverage of what was drawn, transparent where nothing was.
pub const ADDED_LIGHT_ENCODING: Encoding = Encoding::Color {
    storage: ColorStorage::float(FloatWidth::F16, ColorRange::Overshoot),
    space: ColorSpace::LinearSrgb,
    alpha: AlphaEncoding::Premultiplied,
};

const ADDED_FRAGMENT: &str = r"
@group(0) @binding(0) var a: texture_2d<f32>;
@group(0) @binding(1) var b: texture_2d<f32>;

@fragment
fn main(@builtin(position) position: vec4f) -> @location(0) vec4f {
    let texel = vec2<i32>(position.xy);
    let b_texel = min(texel, vec2<i32>(textureDimensions(b)) - 1);
    let a_color = textureLoad(a, texel, 0);
    let b_color = textureLoad(b, b_texel, 0);
    return vec4f(a_color.rgb + b_color.rgb, a_color.a + b_color.a * (1.0 - a_color.a));
}
";

impl TypedDataNode for DtnAddedImages {
    type Outputs = Result<OutputPin<DtyColorImage>>;
    fn expand_into(self, graph: &mut IrGraph) -> Result<OutputPin<DtyColorImage>> {
        let a = self.a.require_producer()?;
        let b = self.b.require_producer()?;
        let color_attachment = {
            let image = {
                let mut image = DtnUninitializedImage::new(ADDED_LIGHT_ENCODING)?;
                image.size.connect(graph.add_node(DtnImageSize::new(a)));
                graph.add_node(image)
            };
            let mut attachment = DtnColorAttachment::new();
            attachment.image.connect(image)?;
            graph.add_node(attachment)
        };
        let accepts = || Accepts::only(ADDED_LIGHT_ENCODING);
        let mut pass = DtnFullscreenPass::new(
            ADDED_FRAGMENT,
            texture_format_of(&ADDED_LIGHT_ENCODING)?,
            TextureReads::ByName(vec![
                ("a".to_owned(), accepts()),
                ("b".to_owned(), accepts()),
            ]),
        )?;
        pass.label = Some(self.label.unwrap_or_else(|| "added images".into()));
        pass.color_attachment.connect(color_attachment);
        pass.input_pin("a")?.connect(a)?;
        pass.input_pin("b")?.connect(b)?;
        graph.add_node(pass)?.try_typed()
    }
}
