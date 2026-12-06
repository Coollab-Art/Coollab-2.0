use crate::hir_graph::{DataOutputNode, HirNode};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, IntoOutputPin, image_type_of, same_as_pin};
use runtime::operations::prelude::*;
use slots::{
    AcceptedEncodings, AcceptedRange, AlphaEncoding, AlphaRemoval, ColorAccepts, ColorParts,
    Format, LeafType, Part, ProducedEncoding, RadianceParts, RadianceToColor, ResolutionSource,
    SlotId, SlotType, StorageFormats, StorageRequirement, Transfer,
};
use utils::Result;

/// Resizes an image to `target_size`, placed and filtered as its pins say; an
/// image already at that size passes through. It filters linear,
/// premultiplied light, which the compiler converts its input to
/// (`254-Encodings as Contracts.md`).
#[derive(Debug, Clone, HirNode)]
#[hir_node(op = OpResizeImage)]
#[hir_node(no_default)]
pub struct HirResizeImage {
    pub label: Option<String>,
    #[hir_node(encodings = linear_premultiplied_light())]
    #[hir_node(storage = half_or_full_floats())]
    pub image: InputPin<DtyAnyImage>,
    pub placement: InputPin<DtyResizePlacement>,
    pub filter: InputPin<DtyInterpolationFilter>,
    pub target_size: InputPin<DtyImageSize>,
    /// What it resizes is an image of, and so what it outputs.
    #[hir_node(ir_only)]
    image_type: LeafType,
}

impl HirResizeImage {
    /// Resizes what `image` outputs, its output an image of the same type.
    pub fn new(image: impl IntoOutputPin) -> Result<Self> {
        let image = image.into_output_pin();
        let mut node = hir_resize_image_with_pins!({
            label: None,
            image_type: image_type_of(&image)?,
        });
        node.image.connect(image)?;
        Ok(node)
    }
}

/// What it filters: linear, premultiplied light - in floats, its `format`.
fn linear_premultiplied_light() -> AcceptedEncodings {
    AcceptedEncodings::Color(ColorAccepts {
        color: Some(ColorParts {
            transfers: Part::List(vec![Transfer::Linear]),
            alphas: Part::List(vec![AlphaEncoding::Premultiplied]),
            range: AcceptedRange::Overshoot,
        }),
        radiance: Some(RadianceParts {
            alphas: Part::List(vec![AlphaEncoding::Premultiplied]),
        }),
        alpha_removal: AlphaRemoval::default(),
        radiance_to_color: RadianceToColor::default(),
    })
}

impl HirResizeImage {
    /// Resized in the encoding it received, once converted to what it
    /// accepts.
    fn produces(&self) -> ProducedEncoding {
        same_as_pin(&self.image.name)
    }
}

impl DataOutputNode for HirResizeImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(self.image_type.clone()))
    }
}

/// What it filters: floats, whose light past 1 and whose precision a filter keeps; a function
/// baked straight at its target size, never resampled twice.
fn half_or_full_floats() -> StorageRequirement {
    StorageRequirement {
        formats: StorageFormats::any_of(Format::F16, [Format::F32]),
        resolution: ResolutionSource::FromInput(SlotId::normalized_from("target_size")),
    }
}

impl_ir_node!(boxed HirResizeImage => typed, ResizeImage, produces Self::produces);
