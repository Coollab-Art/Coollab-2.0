use crate::data_graph::{DataNode, DynOutputNode};
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use runtime::texture_format_of;
use slots::{Encoding, Produces, Shape, SimpleType, SlotType};
use utils::Result;

/// A texture whose content is undefined, for a pass to write. Codegen grants
/// it the usages what it feeds needs beyond what every image allows
/// (`STORAGE_BINDING` for a compute pass's storage texture).
#[derive(Debug, Clone, DataNode)]
#[data_node(no_default)]
pub struct DtnUninitializedImage {
    pub label: Option<String>,
    /// Its texture's format follows it (`texture_format_of`).
    pub encoding: Encoding,
    pub size: InputPin<DtyImageSize>,
}

impl DtnUninitializedImage {
    /// Errs for an encoding no texture stores.
    pub fn new(encoding: Encoding) -> Result<Self> {
        texture_format_of(&encoding)?;
        Ok(dtn_uninitialized_image_with_pins!({
            label: None,
            encoding,
        }))
    }

    fn produces(&self) -> Produces {
        Produces::Fixed(self.encoding)
    }
}

/// An image of what its encoding stores.
impl DynOutputNode for DtnUninitializedImage {
    fn data_type(&self) -> DataType {
        DataType::Slot(SlotType::Simple(SimpleType::storing(
            &self.encoding,
            Shape::Image,
        )))
    }
}

impl_ir_node!(DtnUninitializedImage => typed, UninitializedImage, produces Self::produces);
