use crate::hir_graph::{DataOutputNode, HirNode};
use crate::ir::codegen::Codegen;
use crate::ir::{ColorTarget, impl_ir_node};
use crate::pin::{InputPin, InputPinGroup};
use runtime::operations::prelude::*;
use slots::{ProducedEncoding, SlotType};
use std::hash::Hash;
use utils::Result;

/// A texture whose content is undefined, for a pass to write. Codegen grants
/// it the usages what it feeds needs beyond what every image allows
/// (`STORAGE_BINDING` for a compute pass's storage texture).
#[derive(Debug, Clone, HirNode)]
#[hir_node(no_default)]
pub struct HirUninitializedImage {
    pub label: Option<String>,
    /// Its texture's format follows it (`texture_format_of`).
    #[hir_node(pin_group)]
    pub(crate) stored: ColorTarget,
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

impl HirUninitializedImage {
    /// Codegen errs for data no texture stores.
    pub fn new(stored: impl Into<ColorTarget>) -> Self {
        hir_uninitialized_image_with_pins!({
            label: None,
            stored: stored.into(),
        })
    }

    fn produces(&self) -> ProducedEncoding {
        self.stored.produces()
    }
}

/// An image of what it stores.
impl DataOutputNode for HirUninitializedImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Leaf(self.stored.image_type().clone()))
    }
}

impl_ir_node!(HirUninitializedImage => typed, UninitializedImage, produces Self::produces);
