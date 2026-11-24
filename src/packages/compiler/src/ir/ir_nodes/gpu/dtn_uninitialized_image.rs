use crate::data_graph::{DataNode, DynOutputNode};
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, InputPinGroup, OutputPin, named_by_pin};
use runtime::operations::prelude::*;
use runtime::texture_format_of;
use slots::{Encoding, Produces, Shape, SimpleType, SlotType};
use utils::{Result, internal_error};

/// A texture whose content is undefined, for a pass to write. Codegen grants
/// it the usages what it feeds needs beyond what every image allows
/// (`STORAGE_BINDING` for a compute pass's storage texture).
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnUninitializedImage {
    pub label: Option<String>,
    /// Its texture's format follows it (`texture_format_of`).
    #[data_node(pin_group)]
    pub(crate) encoding: EncodingSlot,
    pub size: InputPin<DtyImageSize>,
}

/// An image's encoding, as a DataNode creating one takes it: known when
/// compiling, or only at runtime, from a pin (the join of the images a pass
/// renders from, `DtnJoinImageEncodings`).
#[derive(Debug, Clone, InputPinGroup)]
pub enum EncodingSlot {
    Fixed {
        encoding: Encoding,
    },
    /// An image of `image_type`, in the encoding `encoding` gives.
    FromPin {
        encoding: InputPin<DtyImageEncoding>,
        image_type: SimpleType,
    },
}

impl EncodingSlot {
    /// Errs for an encoding no texture stores.
    pub(crate) fn fixed(encoding: Encoding) -> Result<Self> {
        texture_format_of(&encoding)?;
        Ok(EncodingSlot::Fixed { encoding })
    }

    /// An image of `image_type`, in the encoding `encoding` gives at
    /// runtime, from its pin named `encoding`.
    pub(crate) fn from_pin(
        image_type: SimpleType,
        encoding: OutputPin<DtyImageEncoding>,
    ) -> Result<Self> {
        if image_type.shape() != Shape::Image {
            return Err(internal_error!(
                "an image encoded at runtime typed {image_type:?}, which is no image"
            ));
        }
        let mut pin = InputPin::new("encoding");
        pin.connect(encoding);
        Ok(EncodingSlot::FromPin {
            encoding: pin,
            image_type,
        })
    }

    /// What an image in this encoding produces.
    pub(crate) fn produces(&self) -> Produces {
        match self {
            EncodingSlot::Fixed { encoding } => Produces::Fixed(*encoding),
            EncodingSlot::FromPin { encoding, .. } => named_by_pin(&encoding.name),
        }
    }

    /// The type of an image in this encoding.
    pub(crate) fn image_type(&self) -> SimpleType {
        match self {
            EncodingSlot::Fixed { encoding } => SimpleType::storing(encoding, Shape::Image),
            EncodingSlot::FromPin { image_type, .. } => image_type.clone(),
        }
    }
}

impl DtnUninitializedImage {
    /// Errs for an encoding no texture stores.
    pub fn new(encoding: Encoding) -> Result<Self> {
        Ok(Self::of(EncodingSlot::fixed(encoding)?))
    }

    /// An image of `image_type`, in the encoding `encoding` gives at runtime.
    pub fn encoded_by(
        image_type: SimpleType,
        encoding: OutputPin<DtyImageEncoding>,
    ) -> Result<Self> {
        Ok(Self::of(EncodingSlot::from_pin(image_type, encoding)?))
    }

    pub(crate) fn of(encoding: EncodingSlot) -> Self {
        dtn_uninitialized_image_with_pins!({
            label: None,
            encoding,
        })
    }

    fn produces(&self) -> Produces {
        self.encoding.produces()
    }
}

/// An image of what its encoding stores.
impl DynOutputNode for DtnUninitializedImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Simple(self.encoding.image_type()))
    }
}

impl_ir_node!(DtnUninitializedImage => typed, UninitializedImage, produces Self::produces);
