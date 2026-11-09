use crate::data_graph::DataNode;
use crate::ir::impl_ir_node;
use crate::pin::InputPin;
use runtime::operations::prelude::*;
use utils::ImageSize;
use values::prelude::{IntMetadata, ValueMetadata};

/// A dimension outside `ImageSize`'s range is a user error at execute; the pins'
/// `min` keeps the editor from offering one in the first place.
#[derive(Debug, Clone, DataNode)]
#[data_node(op = OpImageSizeFromComponents)]
pub struct DtnImageSizeFromComponents {
    pub label: Option<String>,
    pub width: InputPin<DtyInt>,
    pub height: InputPin<DtyInt>,
}

impl DtnImageSizeFromComponents {
    pub fn new() -> Self {
        let mut node = Self::default();
        node.width = node
            .width
            .with_metadata(dimension_metadata(ImageSize::FULL_HD.width().into()));
        node.height = node
            .height
            .with_metadata(dimension_metadata(ImageSize::FULL_HD.height().into()));
        node
    }
}

/// Reads `ImageSize`'s own bounds rather than restating them, so the editor and
/// `ImageSize::new` cannot disagree about what a valid dimension is.
pub(crate) fn dimension_metadata(default: i64) -> ValueMetadata {
    ValueMetadata::Int(IntMetadata {
        default,
        min: Some(ImageSize::MIN_DIMENSION.into()),
        max: Some(ImageSize::MAX_DIMENSION.into()),
        steps: None,
    })
}

impl_ir_node!(DtnImageSizeFromComponents => DtyImageSize, ImageSizeFromComponents);
