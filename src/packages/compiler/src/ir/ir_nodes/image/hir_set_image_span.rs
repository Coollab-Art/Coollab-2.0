use crate::hir_graph::{DataOutputNode, HirNode, StaticOutputs};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, OutputPin, same_as_pin};
use runtime::operations::prelude::*;
use slots::{AcceptedEncodings, Backdrop, ProducedEncoding};

/// The image, spanning the scene frame over `region` - the frame of its own size without one -
/// and `outside` it (`runtime::ImageSpan`): what its producer says, which a function reading it
/// reads at runtime ([`HirReadImageSpan`]), whatever the calls between them. Its pixels are its
/// input's.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpSetImageSpan)]
#[hir_node(no_default)]
pub struct HirSetImageSpan {
    pub label: Option<String>,
    #[hir_node(encodings = AcceptedEncodings::Any)]
    pub image: InputPin<DtyAnyImage>,
    pub outside: InputPin<DtyOutside>,
    pub(crate) region: Option<InputPin<DtyRegion2D>>,
    /// The opaque colour its alpha was composited over, which it shows past its region where it
    /// is transparent there (`runtime::ImageSpan::backdrop`).
    pub backdrop: Option<Backdrop>,
    /// What it outputs: what it is given.
    #[hir_node(ir_only)]
    image_type: DataType,
}

impl HirSetImageSpan {
    /// Of an image of `image_type`.
    pub fn new(image_type: DataType) -> Self {
        hir_set_image_span_with_pins!({
            label: None,
            backdrop: None,
            image_type,
        })
    }

    /// What it is given, as it is.
    fn produces(&self) -> ProducedEncoding {
        same_as_pin(&self.image.name)
    }
}

impl DataOutputNode for HirSetImageSpan {
    fn data_type(&self) -> DataType {
        self.image_type.clone()
    }
}

impl_ir_node!(boxed HirSetImageSpan => typed, SetImageSpan, produces Self::produces);

/// How an image spans the scene frame ([`HirSetImageSpan`]), as a shader reading it as a function
/// of a point takes it.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpReadImageSpan)]
pub struct HirReadImageSpan {
    pub label: Option<String>,
    #[hir_node(encodings = AcceptedEncodings::Any)]
    pub image: InputPin<DtyAnyImage>,
}

impl HirReadImageSpan {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(StaticOutputs, Clone, Copy)]
pub struct ReadImageSpanOutputs {
    /// The region it spans.
    pub region: OutputPin<DtyRegion2D>,
    /// What it is outside it.
    pub outside: OutputPin<DtyOutside>,
    /// What a hardware sampler reads it with.
    pub address_mode: OutputPin<DtySamplerAddressMode>,
    /// The texel it holds past its region where it is transparent there, as a shader loads it
    /// (`runtime::ImageSpan::transparent_texel`).
    pub transparent_texel: OutputPin<DtyVector4>,
}

impl_ir_node!(HirReadImageSpan => outputs ReadImageSpanOutputs, ReadImageSpan);

/// The corners of a region, what a shader reads of it.
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpRegionCorners)]
pub struct HirRegionCorners {
    pub label: Option<String>,
    pub region: InputPin<DtyRegion2D>,
}

impl HirRegionCorners {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(StaticOutputs, Clone, Copy)]
pub struct RegionCornersOutputs {
    /// Its bottom-left corner.
    pub min: OutputPin<DtyVector2>,
    /// Its top-right corner.
    pub max: OutputPin<DtyVector2>,
}

impl_ir_node!(HirRegionCorners => outputs RegionCornersOutputs, RegionCorners);
