use crate::gpu_helpers::ColorTarget;
use crate::hir_graph::{DataOutputNode, HirNode};
use crate::image::image_type_of;
use crate::ir::codegen::Codegen;
use crate::ir::impl_ir_node;
use crate::pin::{InputPin, InputPinGroup, InputPinView, OutputPin, named_by_pin};
use runtime::operations::prelude::*;
use runtime::texture_format_of;
use slots::{Format, LeafType, ProducedEncoding, SlotType, Stored};
use std::hash::Hash;
use utils::{Result, internal_error};

/// A texture whose content is undefined, for a pass to write. Codegen grants
/// it the usages what it feeds needs beyond what every image allows
/// (`STORAGE_BINDING` for a compute pass's storage texture).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirUninitializedImage {
    pub label: Option<String>,
    /// Its texture's format follows it (`texture_format_of`).
    #[hir_node(pin_group)]
    pub(crate) stored: StoredSlot,
    pub size: InputPin<DtyImageSize>,
}

/// What a HirNode takes known when compiling, or only at runtime from what
/// an image-encoding pin gives (`runtime`'s `FixedOrFromPin`).
#[derive(Debug, Clone, InputPinGroup)]
#[expect(
    clippy::large_enum_variant,
    reason = "pins are large, and boxing buys nothing for a HirNode built once"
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

/// How an image stores what it holds, its encoding and its format, as a
/// HirNode creating or rendering into one takes it, and the type of an image
/// of it. Checked when built ([`Self::fixed`], [`Self::from_pin`]).
#[derive(Debug, Clone)]
pub struct StoredSlot {
    stored: FixedOrFromPinSlot<Stored>,
    image_type: LeafType,
}

impl StoredSlot {
    /// Errs for data no texture stores.
    pub(crate) fn fixed(stored: Stored) -> Result<Self> {
        texture_format_of(stored.value_type(), &stored.format())?;
        Ok(Self {
            stored: FixedOrFromPinSlot::Fixed { value: stored },
            image_type: image_type_of(&stored.encoding()),
        })
    }

    /// An image of `image_type`, stored as `encoding` gives at runtime, from
    /// its pin named `pin_name`. Errs for a type of no image.
    pub(crate) fn from_pin(
        pin_name: &str,
        image_type: LeafType,
        encoding: OutputPin<DtyImageEncoding>,
    ) -> Result<Self> {
        if !image_type.is_image() {
            return Err(internal_error!(
                "an image encoded at runtime typed {image_type:?}, which is no image"
            ));
        }
        let mut pin = InputPin::new(pin_name);
        pin.connect(encoding);
        Ok(Self {
            stored: FixedOrFromPinSlot::FromPin { encoding: pin },
            image_type,
        })
    }

    pub(crate) fn image_type(&self) -> &LeafType {
        &self.image_type
    }

    /// What an image stored this way produces.
    fn produces(&self) -> (ProducedEncoding, Option<Format>) {
        match &self.stored {
            FixedOrFromPinSlot::Fixed { value } => (
                ProducedEncoding::Fixed(value.encoding()),
                Some(value.format()),
            ),
            FixedOrFromPinSlot::FromPin { encoding } => (named_by_pin(&encoding.name), None),
        }
    }

    /// The colour target it describes, its pin's producer required.
    pub(crate) fn color_target(&self) -> Result<ColorTarget> {
        Ok(match &self.stored {
            FixedOrFromPinSlot::Fixed { value } => ColorTarget::Fixed(*value),
            FixedOrFromPinSlot::FromPin { encoding } => ColorTarget::FromPin {
                image_type: self.image_type.clone(),
                encoding: encoding.require_producer()?,
            },
        })
    }

    pub(crate) fn lower(&self, codegen: &mut Codegen<'_>) -> Result<EncodingSource> {
        self.stored.lower(codegen)
    }
}

impl InputPinGroup for StoredSlot {
    fn input_pins(&self) -> Vec<&dyn InputPinView> {
        self.stored.input_pins()
    }

    fn input_pins_mut(&mut self) -> Vec<&mut dyn InputPinView> {
        self.stored.input_pins_mut()
    }
}

impl HirUninitializedImage {
    /// Errs for data no texture stores.
    pub fn new(stored: Stored) -> Result<Self> {
        Ok(Self::of(StoredSlot::fixed(stored)?))
    }

    pub(crate) fn of(stored: StoredSlot) -> Self {
        hir_uninitialized_image_with_pins!({
            label: None,
            stored,
        })
    }

    fn produces(&self) -> (ProducedEncoding, Option<Format>) {
        self.stored.produces()
    }
}

/// An image of what it stores.
impl DataOutputNode for HirUninitializedImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(self.stored.image_type.clone()))
    }
}

impl_ir_node!(HirUninitializedImage => typed, UninitializedImage, produces Self::produces);
