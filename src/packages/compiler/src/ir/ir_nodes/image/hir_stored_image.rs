use crate::hir_graph::{DataOutputNode, HirNode};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, IntoOutputPin, OutputPin, TypedAtConstruction, same_as_pin};
use runtime::operations::prelude::*;
use slots::{
    AcceptedEncodings, ProducedEncoding, ResolutionSource, SlotId, StorageFormats,
    StorageRequirement,
};
use utils::Result;

/// The image wired into `image`, passed on as it is - or, for a ValueFunction, the image it is
/// baked into at `resolution` (`insert_bakes`). What a composite reads an image through when a
/// function baked for it takes its resolution from another of its inputs
/// (`ResolutionSource::FromInput`): its own pins are gone once it expands, this one's stay.
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirStoredImage {
    pub label: Option<String>,
    pub image: InputPin<TypedAtConstruction>,
    /// Read only by a bake; an image of its own size keeps it.
    pub resolution: InputPin<DtyImageSize>,
    #[hir_node(ir_only)]
    image_type: DataType,
}

impl HirStoredImage {
    /// `image`, of `image_type`, converted to what `accepts` - what its reader accepts - and
    /// stored in one of `formats` where it is baked.
    pub fn new(
        image: impl IntoOutputPin,
        image_type: DataType,
        accepts: AcceptedEncodings,
        formats: StorageFormats,
        resolution: Option<OutputPin<DtyImageSize>>,
    ) -> Result<Self> {
        let storage = StorageRequirement {
            formats,
            resolution: ResolutionSource::FromInput(SlotId::new("resolution")?),
        };
        let mut image_pin = InputPin::new_typed("image", image_type.clone())
            .with_accepts(accepts)
            .with_storage(storage);
        image_pin.connect(image.into_output_pin())?;
        let mut node = hir_stored_image_with_pins!({
            label: None,
            image: image_pin,
            image_type,
        });
        if let Some(resolution) = resolution {
            node.resolution.connect(resolution);
        }
        Ok(node)
    }

    /// What it is given, as it is.
    fn produces(&self) -> ProducedEncoding {
        same_as_pin(&self.image.name)
    }
}

impl DataOutputNode for HirStoredImage {
    fn data_type(&self) -> DataType {
        self.image_type.clone()
    }
}

impl_ir_node!(boxed HirStoredImage => typed, StoredImage, produces Self::produces);
