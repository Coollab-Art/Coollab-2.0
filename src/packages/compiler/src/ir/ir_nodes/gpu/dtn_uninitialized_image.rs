use crate::data_graph::{DataNode, DynOutputNode};
use crate::image::image_type_of;
use crate::ir::codegen::Codegen;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, InputPinGroup, InputPinView, OutputPin, named_by_pin};
use runtime::operations::prelude::*;
use runtime::texture_format_of;
use slots::{Encoding, Produces, Shape, SimpleType, SlotType};
use std::hash::Hash;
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

/// What a DataNode takes known when compiling, or only at runtime from the
/// encoding a pin gives (`runtime`'s `FixedOrFromPin`).
#[derive(Debug, Clone, InputPinGroup)]
#[expect(
    clippy::large_enum_variant,
    reason = "pins are large, and boxing buys nothing for a DataNode built once"
)]
pub enum FixedOrFromPinSlot<T> {
    Fixed {
        value: T,
    },
    FromPin {
        encoding: InputPin<DtyImageEncoding>,
    },
}

impl<T: Copy + Hash> FixedOrFromPinSlot<T> {
    pub(crate) fn lower(&self, codegen: &mut Codegen<'_>) -> Result<FixedOrFromPin<T>> {
        Ok(match self {
            Self::Fixed { value } => FixedOrFromPin::Fixed(*value),
            Self::FromPin { encoding } => FixedOrFromPin::FromPin(codegen.lower_pin(encoding)?),
        })
    }
}

/// An image's encoding, as a DataNode creating one takes it, and the type of
/// an image in it. Checked when built ([`Self::fixed`], [`Self::from_pin`]).
#[derive(Debug, Clone)]
pub struct EncodingSlot {
    encoding: FixedOrFromPinSlot<Encoding>,
    image_type: SimpleType,
}

impl EncodingSlot {
    /// Errs for an encoding no texture stores.
    pub(crate) fn fixed(encoding: Encoding) -> Result<Self> {
        texture_format_of(&encoding)?;
        Ok(Self {
            encoding: FixedOrFromPinSlot::Fixed { value: encoding },
            image_type: image_type_of(&encoding),
        })
    }

    /// An image of `image_type`, in the encoding `encoding` gives at
    /// runtime, from its pin named `encoding`. Errs for a type of no image.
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
        Ok(Self {
            encoding: FixedOrFromPinSlot::FromPin { encoding: pin },
            image_type,
        })
    }

    /// What an image in this encoding produces.
    fn produces(&self) -> Produces {
        match &self.encoding {
            FixedOrFromPinSlot::Fixed { value } => Produces::Fixed(*value),
            FixedOrFromPinSlot::FromPin { encoding } => named_by_pin(&encoding.name),
        }
    }

    pub(crate) fn lower(&self, codegen: &mut Codegen<'_>) -> Result<EncodingSource> {
        self.encoding.lower(codegen)
    }
}

impl InputPinGroup for EncodingSlot {
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.encoding.input_pins()
    }

    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.encoding.input_pins_mut()
    }
}

impl DtnUninitializedImage {
    /// Errs for an encoding no texture stores.
    pub fn new(encoding: Encoding) -> Result<Self> {
        Ok(Self::of(EncodingSlot::fixed(encoding)?))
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
        DataType::Slot(SlotType::Simple(self.encoding.image_type.clone()))
    }
}

impl_ir_node!(DtnUninitializedImage => typed, UninitializedImage, produces Self::produces);
