use crate::hir_graph::{DynOutputNode, HirNode};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, IntoOutputPin, PinType, image_type_of, same_as_pin};
use runtime::operations::prelude::*;
use slots::{
    AcceptedRange, Accepts, AlphaEncoding, AlphaRemoval, ColorAccepts, ColorParts, ColorSpace,
    FloatWidth, LeafType, NormalizedWidth, Part, Produces, RadianceParts, RadianceToColor,
    SlotType,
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
    #[hir_node(accepts = linear_premultiplied_light())]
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

/// What it filters: linear, premultiplied light, in floats.
fn linear_premultiplied_light() -> Accepts {
    Accepts::Color(ColorAccepts {
        color: Some(ColorParts {
            spaces: Part::List(vec![ColorSpace::LinearSrgb]),
            alphas: Part::List(vec![AlphaEncoding::Premultiplied]),
            widths: Part::List(vec![NormalizedWidth::F16, NormalizedWidth::F32]),
            range: AcceptedRange::Overshoot,
        }),
        radiance: Some(RadianceParts {
            alphas: Part::List(vec![AlphaEncoding::Premultiplied]),
            widths: Part::List(vec![FloatWidth::F16, FloatWidth::F32]),
        }),
        alpha_removal: AlphaRemoval::default(),
        radiance_to_color: RadianceToColor::default(),
    })
}

impl HirResizeImage {
    /// Resized in the encoding it received, once converted to what it
    /// accepts.
    fn produces(&self) -> Produces {
        same_as_pin(&self.image.name)
    }
}

impl DynOutputNode for HirResizeImage {
    fn pin_type(&self) -> PinType {
        DataType::Slot(SlotType::Leaf(self.image_type.clone())).into()
    }
}

impl_ir_node!(boxed HirResizeImage => typed, ResizeImage, produces Self::produces);
