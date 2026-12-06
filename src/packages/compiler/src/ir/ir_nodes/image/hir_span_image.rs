use crate::hir_graph::{DataOutputNode, HirNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin, same_as_pin};
use runtime::operations::prelude::*;
use slots::{AcceptedEncodings, ProducedEncoding};

/// The image, spanning the scene frame from `region_min` to `region_max` - both or neither: the
/// frame of its own size without them - and `outside` it (`runtime::ImageSpan`): what its
/// producer says, which a function reading it reads at runtime ([`HirImageSpan`]), whatever the
/// calls between them. Its pixels are its input's.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpSpanImage)]
#[hir_node(no_default)]
pub struct HirSpanImage {
    pub label: Option<String>,
    #[hir_node(encodings = AcceptedEncodings::Any)]
    pub image: InputPin<DtyAnyImage>,
    pub outside: InputPin<DtyOutside>,
    pub(crate) region_min: Option<InputPin<DtyVector2>>,
    pub(crate) region_max: Option<InputPin<DtyVector2>>,
    /// What it outputs: what it is given.
    #[hir_node(ir_only)]
    image_type: DataType,
}

impl HirSpanImage {
    /// Of an image of `image_type`.
    pub fn new(image_type: DataType) -> Self {
        hir_span_image_with_pins!({
            label: None,
            image_type,
        })
    }

    /// What it is given, as it is.
    fn produces(&self) -> ProducedEncoding {
        same_as_pin(&self.image.name)
    }
}

impl DataOutputNode for HirSpanImage {
    fn data_type(&self) -> DataType {
        self.image_type.clone()
    }
}

impl_ir_node!(boxed HirSpanImage => typed, SpanImage, produces Self::produces);

/// How an image spans the scene frame ([`HirSpanImage`]), as a shader reading it as a function of
/// a point takes it.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpImageSpan)]
pub struct HirImageSpan {
    pub label: Option<String>,
    #[hir_node(encodings = AcceptedEncodings::Any)]
    pub image: InputPin<DtyAnyImage>,
}

impl HirImageSpan {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(StaticOutputs, Clone, Copy)]
pub struct ImageSpanOutputs {
    /// The corners of the region it spans.
    pub min: OutputPin<DtyVector2>,
    pub max: OutputPin<DtyVector2>,
    /// What it is outside it, the number a shader reads (`slots::Outside::shader_index`).
    pub outside: OutputPin<DtyInteger>,
    /// What a hardware sampler reads it with.
    pub address_mode: OutputPin<DtySamplerAddressMode>,
}

impl_ir_node!(HirImageSpan => outputs ImageSpanOutputs, ImageSpan);
